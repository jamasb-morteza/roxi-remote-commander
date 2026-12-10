// Serve the actual Laravel router over a real ephemeral HTTPS socket. Only the
// test executable owns this listener; no installed web service is changed.
pub async fn run(
    app: &laravel::Application,
    resource: &str,
    issuer: &str,
    org: &str,
    project: &str,
    client_id: &str,
    root: &std::path::Path,
) -> laravel::Result<()> {
    use hyper_util::rt::TokioIo;
    use laravel::axum::{
        body::Body,
        extract::ConnectInfo,
        http::{Request, Response, StatusCode, Uri},
    };
    use std::{convert::Infallible, sync::Arc, time::Duration};
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{
            self,
            pki_types::{CertificateDer, PrivatePkcs8KeyDer},
        },
    };
    use tower::ServiceExt;

    let url = reqwest::Url::parse(resource).unwrap();
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    let port = url.port().unwrap();
    let authority = format!("127.0.0.1:{port}");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(std::fs::read(root.join("mcp-cert.der")).unwrap())],
            PrivatePkcs8KeyDer::from(std::fs::read(root.join("mcp-key.der")).unwrap()).into(),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    app.boot().await?;
    let router = app.clone().into_router();
    let server = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        loop {
            while connections.try_join_next().is_some() {}
            let (socket, peer) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            let router = router.clone();
            let authority = authority.clone();
            connections.spawn(async move {
                let Ok(Ok(stream)) = tokio::time::timeout(Duration::from_secs(5), acceptor.accept(socket)).await else {
                    return;
                };
                let service = hyper::service::service_fn(move |request: Request<hyper::body::Incoming>| {
                    let router = router.clone();
                    let authority = authority.clone();
                    async move {
                        let (mut parts, body) = request.into_parts();
                        // TLS termination is here; no forwarded headers are trusted.
                        if parts.headers.get("host").and_then(|h| h.to_str().ok()) != Some(authority.as_str()) {
                            return Ok::<_, Infallible>(
                                Response::builder()
                                    .status(StatusCode::MISDIRECTED_REQUEST)
                                    .body(Body::empty())
                                    .unwrap(),
                            );
                        }
                        for h in [
                            "forwarded",
                            "x-forwarded-host",
                            "x-forwarded-proto",
                            "x-forwarded-port",
                            "x-forwarded-for",
                        ] {
                            parts.headers.remove(h);
                        }
                        let path = parts.uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
                        parts.uri = Uri::try_from(format!("https://{authority}{path}")).unwrap();
                        parts.extensions.insert(ConnectInfo(peer));
                        let response = router
                            .oneshot(Request::from_parts(parts, Body::new(body)))
                            .await
                            .unwrap();
                        Ok(response)
                    }
                });
                let _ = tokio::time::timeout(
                    Duration::from_secs(45),
                    hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service),
                )
                .await;
            });
        }
    });
    let outcome = tokio::time::timeout(
        Duration::from_secs(45),
        tokio::process::Command::new("node")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/mcp_oauth_client.mjs"
            ))
            .env("NODE_EXTRA_CA_CERTS", root.join("ca.pem"))
            .env("ROXI_QA_IDP_DIR", root)
            .env("ROXI_QA_RESOURCE", resource)
            .env("ROXI_QA_ISSUER", issuer)
            .env("ROXI_QA_CLIENT_ID", client_id)
            .env("ROXI_QA_PROJECT", project)
            .env("ROXI_QA_ORGANIZATION", org)
            .env_remove("NODE_TLS_REJECT_UNAUTHORIZED")
            .kill_on_drop(true)
            .output(),
    )
    .await;
    server.abort();
    let _ = server.await;
    let output = outcome.expect("external MCP client timed out").expect("launch MCP SDK");
    assert!(
        output.status.success(),
        "external MCP SDK failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    println!("{}", String::from_utf8_lossy(&output.stdout));
    Ok(())
}
