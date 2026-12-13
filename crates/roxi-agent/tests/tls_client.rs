use futures_util::{SinkExt, StreamExt};
use roxi_agent::{
    Error,
    connections::{
        client::heartbeat_session_with_status,
        supervisor::{State, Supervisor},
    },
};
use serde_json::json;
use std::time::Duration;
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{Request, Response},
    },
};
use uuid::Uuid;
mod support;
use support::tls_fixture;
#[tokio::test]
async fn real_tls_client_checks_ack_and_two_profiles_reconnect_independently() {
    let (acceptor, config) = tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(8);
    let server = tokio::spawn(async move {
        let mut seen = std::collections::BTreeMap::<String, usize>::new();
        for _ in 0..3 {
            let (tcp, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(tcp).await.unwrap();
            let mut token = String::new();
            let mut ws = accept_hdr_async(tls, |req: &Request, mut resp: Response| {
                assert_eq!(req.uri().path(), "/agent/v1/connect");
                token = req.headers()["authorization"].to_str().unwrap().to_string();
                resp.headers_mut()
                    .insert("sec-websocket-protocol", "roxi.device.v1".parse().unwrap());
                Ok(resp)
            })
            .await
            .unwrap();
            let count = seen.entry(token.clone()).or_default();
            *count += 1;
            let closes = token == format!("Bearer {}", "ab".repeat(32)) && *count == 1;
            let tx = tx.clone();
            tokio::spawn(async move {
                let id = Uuid::new_v4();
                ws.send(Message::Text(json!({"version":1,"session_id":id,"generation":1,"heartbeat_interval_secs":20,"offline_threshold_secs":60,"remote_execution_enabled":false}).to_string().into())).await.unwrap();
                let msg = ws.next().await.unwrap().unwrap();
                let mut frame: serde_json::Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
                assert_eq!(frame["session_id"], id.to_string());
                assert_eq!(frame["sequence"], 1);
                assert_eq!(frame["body"]["kind"], "heartbeat");
                frame["body"]["kind"] = "heartbeat_ack".into();
                ws.send(Message::Text(frame.to_string().into())).await.unwrap();
                tx.send(token).await.unwrap();
                if closes {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let _ = ws.close(None).await;
                } else {
                    let _ = ws.next().await;
                }
            });
        }
    });
    let mut s = Supervisor::default();
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    for (id, token) in [(a, "ab".repeat(32)), (b, "cd".repeat(32))] {
        let origin = origin.clone();
        let config = config.clone();
        s.start_with_status(id, move |status| {
            let origin = origin.clone();
            let token = token.clone();
            let tls = config.clone();
            async move { heartbeat_session_with_status(&origin, &token, tls, Some(status)).await }
        })
        .unwrap();
    }
    let mut received = Vec::new();
    for _ in 0..3 {
        received.push(timeout(Duration::from_secs(8), rx.recv()).await.unwrap().unwrap());
    }
    assert_eq!(
        received
            .iter()
            .filter(|x| *x == &format!("Bearer {}", "ab".repeat(32)))
            .count(),
        2
    );
    assert_eq!(
        received
            .iter()
            .filter(|x| *x == &format!("Bearer {}", "cd".repeat(32)))
            .count(),
        1
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.state(a), Some(State::Online));
    assert_eq!(s.state(b), Some(State::Online));
    s.stop(a).await.unwrap();
    assert_eq!(s.state(b), Some(State::Online));
    s.stop(b).await.unwrap();
    server.await.unwrap();
}
#[tokio::test]
async fn insecure_origins_and_credentials_rejected_before_connection() {
    let (_, config) = tls_fixture();
    assert!(matches!(
        heartbeat_session_with_status("http://localhost", &"ab".repeat(32), config.clone(), None).await,
        Err(Error::Invalid)
    ));
    assert!(matches!(
        heartbeat_session_with_status("https://localhost/path", &"ab".repeat(32), config.clone(), None).await,
        Err(Error::Invalid)
    ));
    assert!(matches!(
        heartbeat_session_with_status("https://localhost", "invalid", config, None).await,
        Err(Error::Invalid)
    ));
}
#[tokio::test]
async fn abrupt_socket_drop_returns_transport_error_and_unexpected_frame_rejects_auth() {
    let (acceptor, config) = tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let server = tokio::spawn(async move {
        for mode in ["abrupt_drop", "reconnect_ok", "unexpected_text"] {
            let (tcp, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(tcp).await.unwrap();
            let mut ws = accept_hdr_async(tls, |req: &Request, mut resp: Response| {
                assert_eq!(req.uri().path(), "/agent/v1/connect");
                resp.headers_mut()
                    .insert("sec-websocket-protocol", "roxi.device.v1".parse().unwrap());
                Ok(resp)
            })
            .await
            .unwrap();
            let id = Uuid::new_v4();
            ws.send(Message::Text(json!({"version":1,"session_id":id,"generation":1,"heartbeat_interval_secs":20,"offline_threshold_secs":60,"remote_execution_enabled":false}).to_string().into())).await.unwrap();
            let msg = ws.next().await.unwrap().unwrap();
            let mut frame: serde_json::Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
            frame["body"]["kind"] = "heartbeat_ack".into();
            ws.send(Message::Text(frame.to_string().into())).await.unwrap();
            match mode {
                "abrupt_drop" => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    drop(ws);
                }
                "reconnect_ok" => {
                    let _ = ws.next().await;
                }
                "unexpected_text" => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    ws.send(Message::Text("{\"unexpected\":true}".into())).await.unwrap();
                    let _ = ws.next().await;
                }
                _ => unreachable!(),
            }
        }
    });
    let mut supervisor = Supervisor::default();
    let profile = Uuid::new_v4();
    let token = "ef".repeat(32);
    let mut watch = {
        let origin = origin.clone();
        let token = token.clone();
        let config = config.clone();
        supervisor
            .start_with_status(profile, move |status| {
                let origin = origin.clone();
                let token = token.clone();
                let tls = config.clone();
                async move { heartbeat_session_with_status(&origin, &token, tls, Some(status)).await }
            })
            .unwrap();
        supervisor.watch(profile).unwrap()
    };
    let mut online_transitions = 0usize;
    timeout(Duration::from_secs(8), async {
        while online_transitions < 2 {
            watch.changed().await.unwrap();
            let state = *watch.borrow();
            assert_ne!(state, State::AuthenticationRejected);
            if state == State::Online {
                online_transitions += 1;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(supervisor.state(profile), Some(State::Online));
    supervisor.stop(profile).await.unwrap();
    assert!(matches!(
        heartbeat_session_with_status(&origin, &token, config, None).await,
        Err(Error::Authentication)
    ));
    server.await.unwrap();
}
