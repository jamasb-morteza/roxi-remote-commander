use crate::domains::connections::services::{
    gateway,
    issuer::{NativeIssuer, load_server_identity},
    issuer_http,
};
use laravel::console::{Console, command};
use std::{net::SocketAddr, path::PathBuf, sync::Arc};
use tokio::net::TcpListener;

fn bind_address(name: &str, default: &str) -> laravel::Result<SocketAddr> {
    let value = std::env::var(name).unwrap_or_else(|_| default.into());
    let addr: SocketAddr = value.parse().map_err(|_| laravel::abort(422))?;
    laravel::abort_unless(addr.ip().is_loopback() && addr.port() > 0, 422)?;
    Ok(addr)
}

/// Explicit opt-in, separate native service process; no public bind or TLS termination proxy.
#[command("roxi:serve-managed-transport")]
async fn serve_managed_transport(console: &mut Console) -> laravel::Result<()> {
    laravel::abort_unless(crate::config::managed_transport::production_enabled(), 403)?;
    let dir = PathBuf::from(std::env::var_os("ROXI_MANAGED_CA_DIRECTORY").ok_or_else(|| laravel::abort(422))?);
    let tls_dir = PathBuf::from(std::env::var_os("ROXI_MANAGED_TLS_DIRECTORY").ok_or_else(|| laravel::abort(422))?);
    let issuer = Arc::new(NativeIssuer::from_private_directory(&dir)?);
    let (chain, key) = load_server_identity(&tls_dir)?;
    let (wss_chain, wss_key) = (chain.clone(), key.clone_key());
    let https = bind_address("ROXI_MANAGED_HTTPS_BIND", "127.0.0.1:18741")?;
    let wss = bind_address("ROXI_MANAGED_WSS_BIND", "127.0.0.1:18742")?;
    laravel::abort_if(https == wss, 422)?;
    let http_listener = TcpListener::bind(https).await.map_err(|_| laravel::abort(500))?;
    let wss_listener = TcpListener::bind(wss).await.map_err(|_| laravel::abort(500))?;
    let operational = crate::config::alpha_web::production_operations_enabled();
    console.line(format!(
        "Managed certificate HTTPS: {https}; mTLS WebSocket: {wss}; remote execution {}",
        if operational {
            "enabled (explicit opt-in)"
        } else {
            "disabled"
        }
    ));
    let roots = issuer.roots();
    if operational {
        tokio::try_join!(
            issuer_http::serve(http_listener, issuer, chain, key),
            gateway::serve_mtls_operational(wss_listener, roots, wss_chain, wss_key)
        )
        .map_err(|_| laravel::abort(500))?;
    } else {
        tokio::try_join!(
            issuer_http::serve(http_listener, issuer, chain, key),
            gateway::serve_mtls(wss_listener, roots, wss_chain, wss_key)
        )
        .map_err(|_| laravel::abort(500))?;
    }
    Ok(())
}
