//! Bounded native TLS 1.3 HTTPS control lane. Optional client certificate is only for
//! explicitly approved enrollment/recovery or exact issuance replay. Credential APIs
//! require verified mTLS. No forwarding-header trust, redirects, or public deployment.
use crate::domains::{
    connections::{
        actions::{certificate_pins, issue_certificate},
        dto::issuance::IssueRequest,
        services::issuer::NativeIssuer,
    },
    credentials::{
        actions::managed_credentials,
        dto::credential::{ChallengeRequest, ExchangeRequest},
    },
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Method, Request, Response,
    body::{Bytes, Incoming},
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use std::{convert::Infallible, io, sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer},
    },
};
fn response(status: u16, value: serde_json::Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .header("cache-control", "no-store")
        .header("connection", "close")
        .body(Full::new(Bytes::from(value.to_string())))
        .expect("static response")
}
async fn parse<T: serde::de::DeserializeOwned>(req: Request<Incoming>, limit: usize) -> laravel::Result<T> {
    laravel::abort_unless(
        req.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(';').next())
            == Some("application/json"),
        415,
    )?;
    let body = Limited::new(req.into_body(), limit)
        .collect()
        .await
        .map_err(|_| laravel::abort(413))?
        .to_bytes();
    serde_json::from_slice(&body).map_err(|_| laravel::abort(422))
}
async fn route(
    req: Request<Incoming>,
    issuer: &NativeIssuer,
    peer: Option<&str>,
) -> laravel::Result<serde_json::Value> {
    laravel::abort_if(req.uri().query().is_some() || req.headers().contains_key("origin"), 400)?;
    let value = match (req.method(), req.uri().path()) {
        (&Method::POST, "/api/agent/v1/certificates/issue") => {
            let input: IssueRequest = parse(req, 20000).await?;
            serde_json::to_value(issue_certificate::issue(issuer, &input, peer).await?)
        }
        (&Method::POST, "/api/agent/v1/auth/challenge") => {
            let peer = peer.ok_or_else(|| laravel::abort(401))?;
            let input: ChallengeRequest = parse(req, 4096).await?;
            serde_json::to_value(managed_credentials::challenge(&input.device_id, peer).await?)
        }
        (&Method::POST, "/api/agent/v1/auth/exchange") => {
            let peer = peer.ok_or_else(|| laravel::abort(401))?;
            let input: ExchangeRequest = parse(req, 4096).await?;
            serde_json::to_value(managed_credentials::exchange(&input.challenge_id, &input.signature, peer).await?)
        }
        (&Method::GET, "/api/agent/v1/auth/identity") => {
            let peer = peer.ok_or_else(|| laravel::abort(401))?;
            let token = req
                .headers()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .ok_or_else(|| laravel::abort(401))?;
            serde_json::to_value(managed_credentials::identity(token, peer).await?)
        }
        _ => return Err(laravel::abort(404)),
    };
    value.map_err(|_| laravel::abort(500))
}
#[allow(deprecated)]
pub async fn serve(
    listener: TcpListener,
    issuer: Arc<NativeIssuer>,
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> io::Result<()> {
    if !crate::config::managed_transport::enabled()
        || !listener.local_addr()?.ip().is_loopback()
        || (crate::config::managed_transport::production_enabled() && !issuer.is_intermediate())
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "managed transport not enabled or invalid listener/issuer",
        ));
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let invalid = |_| io::Error::new(io::ErrorKind::InvalidInput, "invalid issuer TLS configuration");
    let verifier =
        rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(issuer.roots()), provider.clone())
            .allow_unauthenticated()
            .build()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid client roots"))?;
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(invalid)?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, key)
        .map_err(invalid)?;
    config.send_tls13_tickets = 0;
    config.max_early_data_size = 0;
    let tls = TlsAcceptor::from(Arc::new(config));
    let mut tasks = FuturesUnordered::new();
    loop {
        tokio::select! {
          next=listener.accept(),if tasks.len()<16=>{let (socket,peer)=next?;if peer.ip().is_loopback(){tasks.push(connection(socket,tls.clone(),issuer.clone()));}},
          _=tasks.next(),if !tasks.is_empty()=>{}
        }
    }
}
async fn connection(socket: TcpStream, tls: TlsAcceptor, issuer: Arc<NativeIssuer>) {
    let _ = timeout(Duration::from_secs(12), async {
        let Ok(stream) = tls.accept(socket).await else { return };
        let peer = stream
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|v| v.first())
            .map(|cert| certificate_pins::fingerprint(cert.as_ref()));
        let peer = match peer {
            Some(Ok(fp)) => Some(fp),
            None => None,
            _ => return,
        };
        let svc = service_fn(move |req| {
            let issuer = issuer.clone();
            let peer = peer.clone();
            async move {
                let resp = match route(req, &issuer, peer.as_deref()).await {
                    Ok(value) => response(200, value),
                    Err(e) => {
                        #[cfg(feature = "qa-restricted-runtime")]
                        if laravel::db::manager().default_connection_name() == "qa_issuer" {
                            eprintln!("QA issuer rejected: {e:#}");
                        }
                        response(e.status().as_u16(), serde_json::json!({"error":"request rejected"}))
                    }
                };
                Ok::<_, Infallible>(resp)
            }
        });
        let _ = hyper::server::conn::http1::Builder::new()
            .keep_alive(false)
            .max_buf_size(32768)
            .serve_connection(TokioIo::new(stream), svc)
            .await;
    })
    .await;
}
