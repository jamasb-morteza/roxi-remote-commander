//! Heartbeat-only client adapter; caller must supply a short-lived credential from a verified auth flow.
use crate::{Error, Result};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use tokio::{net::TcpStream, time::timeout};
use tokio_rustls::{
    TlsConnector,
    rustls::{self, pki_types::ServerName},
};
use tokio_tungstenite::{
    client_async_with_config,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};
use url::Url;
use uuid::Uuid;
pub(super) const LIMIT: usize = 256 * 1024;
pub(super) const OPS_LIMIT: usize = 2_621_440;
pub(super) const WAIT: Duration = Duration::from_secs(8);
pub(super) const OPS_WAIT: Duration = Duration::from_secs(15);
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Welcome {
    pub(super) version: u16,
    pub(super) session_id: Uuid,
    pub(super) generation: u64,
    pub(super) heartbeat_interval_secs: u64,
    pub(super) offline_threshold_secs: u64,
    pub(super) remote_execution_enabled: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Body {
    Heartbeat,
    HeartbeatAck,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
    pub(super) version: u16,
    pub(super) session_id: Uuid,
    pub(super) generation: u64,
    pub(super) sequence: u64,
    pub(super) message_id: Uuid,
    pub(super) body: Body,
}
/// Explicit authenticated endpoint must match the configured profile origin. No arbitrary redirect.
pub async fn heartbeat_session(origin: &str, token: &str, tls: Arc<rustls::ClientConfig>) -> Result<()> {
    heartbeat_session_with_status(origin, token, tls, None).await
}
pub async fn heartbeat_session_with_status(
    origin: &str,
    token: &str,
    tls: Arc<rustls::ClientConfig>,
    status: Option<tokio::sync::watch::Sender<super::supervisor::State>>,
) -> Result<()> {
    let (mut socket, w) = connect_session(origin, token, tls, "roxi.device.v1").await?;
    let mut sequence = 0u64;
    loop {
        sequence = sequence.checked_add(1).ok_or(Error::Invalid)?;
        let frame = Frame {
            version: 1,
            session_id: w.session_id,
            generation: w.generation,
            sequence,
            message_id: Uuid::new_v4(),
            body: Body::Heartbeat,
        };
        timeout(
            WAIT,
            socket.send(Message::Text(
                serde_json::to_string(&frame).map_err(|_| Error::Invalid)?.into(),
            )),
        )
        .await
        .map_err(|_| Error::Transport)?
        .map_err(|_| Error::Transport)?;
        let message = timeout(WAIT, socket.next())
            .await
            .map_err(|_| Error::Transport)?
            .ok_or(Error::Transport)?
            .map_err(|_| Error::Transport)?;
        let ack: Frame =
            serde_json::from_str(message.to_text().map_err(|_| Error::Transport)?).map_err(|_| Error::Transport)?;
        if ack.version != frame.version
            || ack.session_id != frame.session_id
            || ack.generation != frame.generation
            || ack.sequence != frame.sequence
            || ack.message_id != frame.message_id
            || ack.body != Body::HeartbeatAck
        {
            return Err(Error::Authentication);
        }
        if let Some(status) = &status {
            status.send_replace(super::supervisor::State::Online);
        }
        let sleep = tokio::time::sleep(Duration::from_secs(w.heartbeat_interval_secs));
        tokio::pin!(sleep);
        loop {
            tokio::select! {
              _=&mut sleep=>break,
              incoming=socket.next()=>match incoming {
                Some(Ok(Message::Ping(_)))=>{timeout(WAIT,socket.flush()).await.map_err(|_|Error::Transport)?.map_err(|_|Error::Transport)?;},
                Some(Ok(Message::Pong(_)))=>{},
                Some(Ok(Message::Close(_)))|Some(Err(_))|None=>return Err(Error::Transport),
                Some(Ok(_))=>return Err(Error::Authentication)
              }
            }
        }
    }
}

pub(super) type Socket = tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>;
pub(super) async fn connect_session(
    origin: &str,
    token: &str,
    tls: Arc<rustls::ClientConfig>,
    protocol: &str,
) -> Result<(Socket, Welcome)> {
    let u = Url::parse(origin).map_err(|_| Error::Invalid)?;
    if u.scheme() != "https"
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.path() != "/"
        || u.query().is_some()
        || u.fragment().is_some()
        || token.len() != 64
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Error::Invalid);
    }
    let host = u.host_str().ok_or(Error::Invalid)?;
    let port = u.port_or_known_default().ok_or(Error::Invalid)?;
    let tcp = timeout(WAIT, TcpStream::connect((host, port)))
        .await
        .map_err(|_| Error::Transport)?
        .map_err(|_| Error::Transport)?;
    if matches!(protocol, "roxi.device.mutation.v1" | "roxi.device.process.v1") && !tcp.peer_addr()?.ip().is_loopback()
    {
        return Err(Error::Authentication);
    }
    let tls = timeout(
        WAIT,
        TlsConnector::from(tls).connect(ServerName::try_from(host.to_owned()).map_err(|_| Error::Invalid)?, tcp),
    )
    .await
    .map_err(|_| Error::Transport)?
    .map_err(|_| Error::Transport)?;
    if tls.get_ref().1.protocol_version() != Some(rustls::ProtocolVersion::TLSv1_3) {
        return Err(Error::Authentication);
    }
    let url = format!("wss://{}/agent/v1/connect", u.authority());
    let mut req = url.into_client_request().map_err(|_| Error::Invalid)?;
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {token}").parse().map_err(|_| Error::Invalid)?,
    );
    req.headers_mut()
        .insert("sec-websocket-protocol", protocol.parse().map_err(|_| Error::Invalid)?);
    let max_frame = if protocol == super::managed_ops::OPS_SUBPROTOCOL {
        OPS_LIMIT
    } else {
        LIMIT
    };
    let config = WebSocketConfig::default()
        .read_buffer_size(4096)
        .write_buffer_size(4096)
        .max_write_buffer_size(max_frame + 8192)
        .max_message_size(Some(max_frame))
        .max_frame_size(Some(max_frame));
    let (mut socket, response) = match timeout(WAIT, client_async_with_config(req, tls, Some(config))).await {
        Ok(Ok(v)) => v,
        Ok(Err(tokio_tungstenite::tungstenite::Error::Http(r))) if matches!(r.status().as_u16(), 401 | 403) => {
            return Err(Error::Authentication);
        }
        _ => return Err(Error::Transport),
    };
    if response
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())
        != Some(protocol)
    {
        return Err(Error::Authentication);
    }
    let message = timeout(WAIT, socket.next())
        .await
        .map_err(|_| Error::Transport)?
        .ok_or(Error::Authentication)?
        .map_err(|_| Error::Transport)?;
    let w: Welcome = serde_json::from_str(message.to_text().map_err(|_| Error::Authentication)?)
        .map_err(|_| Error::Authentication)?;
    if w.version != 1
        || w.session_id.is_nil()
        || w.generation == 0
        || w.heartbeat_interval_secs != 20
        || w.offline_threshold_secs != 60
        || w.remote_execution_enabled
    {
        return Err(Error::Authentication);
    }
    Ok((socket, w))
}
