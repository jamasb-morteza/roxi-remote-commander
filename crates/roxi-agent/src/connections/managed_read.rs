//! Explicit read pilot session. No server-pushed execution or implicit claim.
use crate::{
    Error, Result,
    connections::{
        client::{self, Body, Frame, LIMIT, Socket, WAIT, Welcome},
        credentials::{Access, Principal},
    },
    jobs::read::{Completion, Lease, Offer, WireReceipt},
    profiles::{ServerBinding, Store},
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Instant};
use tokio::time::timeout;
use tokio_rustls::rustls;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Command<'a> {
    Offer {
        job_id: Uuid,
    },
    Claim {
        job_id: Uuid,
        signature: String,
    },
    Check {
        job_id: Uuid,
        dispatch_id: Uuid,
    },
    CancelAck {
        job_id: Uuid,
        dispatch_id: Uuid,
    },
    Complete {
        job_id: Uuid,
        dispatch_id: Uuid,
        receipt: &'a WireReceipt,
    },
}
#[derive(Serialize)]
struct Request<'a> {
    session_id: Uuid,
    generation: u64,
    sequence: u64,
    request_id: Uuid,
    command: Command<'a>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    session_id: Uuid,
    generation: u64,
    sequence: u64,
    request_id: Uuid,
    result: Outcome,
}
#[derive(Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case", deny_unknown_fields)]
enum Outcome {
    Offer(Offer),
    Lease(Lease),
    Current,
    CancelRequested,
    Completion(Completion),
    Rejected,
}
pub struct ManagedReadSession {
    socket: Socket,
    welcome: Welcome,
    profile: Uuid,
    principal: Principal,
    binding: ServerBinding,
    heartbeat: u64,
    sequence: u64,
    last_heartbeat: Instant,
    usable: bool,
}
impl ManagedReadSession {
    pub async fn connect(store: &Store, id: Uuid, access: &Access, tls: Arc<rustls::ClientConfig>) -> Result<Self> {
        let cfg = store.managed_config(id)?.ok_or(Error::Authentication)?;
        let binding = store.binding(id)?.ok_or(Error::Authentication)?;
        if binding.profile_id != access.principal.profile_id
            || binding.device_id != access.principal.device_id
            || cfg.organization_id != access.principal.organization_id
            || access.principal.generation <= 0
            || access.principal.user_id <= 0
            || store.tls_status(id)?.is_none()
        {
            return Err(Error::Authentication);
        }
        let origin = cfg.gateway_origin.unwrap_or(store.load(id)?.origin);
        let (socket, welcome) =
            client::connect_session(&origin, access.token.as_str(), tls, "roxi.device.read.v1").await?;
        if welcome.generation <= access.principal.generation as u64 {
            return Err(Error::Authentication);
        }
        let principal = Principal {
            organization_id: access.principal.organization_id,
            profile_id: access.principal.profile_id,
            device_id: access.principal.device_id,
            user_id: access.principal.user_id,
            generation: i64::try_from(welcome.generation).map_err(|_| Error::Authentication)?,
        };
        let mut session = Self {
            socket,
            welcome,
            profile: id,
            principal,
            binding,
            heartbeat: 0,
            sequence: 0,
            last_heartbeat: Instant::now(),
            usable: true,
        };
        session.beat().await?;
        Ok(session)
    }
    pub(crate) fn is_usable(&self) -> bool {
        self.usable
    }
    pub fn profile(&self) -> Uuid {
        self.profile
    }
    pub fn principal(&self) -> &Principal {
        &self.principal
    }
    async fn exchange<T: Serialize, R: serde::de::DeserializeOwned>(&mut self, frame: &T) -> Result<R> {
        if !self.usable {
            return Err(Error::Transport);
        }
        let body = serde_json::to_string(frame).map_err(|_| Error::Invalid)?;
        if body.len() > LIMIT {
            return Err(Error::Capacity);
        }
        self.usable = false;
        timeout(WAIT, self.socket.send(Message::Text(body.into())))
            .await
            .map_err(|_| Error::Transport)?
            .map_err(|_| Error::Transport)?;
        let msg = timeout(WAIT, self.socket.next())
            .await
            .map_err(|_| Error::Transport)?
            .ok_or(Error::Transport)?
            .map_err(|_| Error::Transport)?;
        let value = serde_json::from_str(msg.to_text().map_err(|_| Error::Authentication)?)
            .map_err(|_| Error::Authentication)?;
        Ok(value)
    }
    pub async fn beat(&mut self) -> Result<()> {
        self.heartbeat = self.heartbeat.checked_add(1).ok_or(Error::Invalid)?;
        let frame = Frame {
            version: 1,
            session_id: self.welcome.session_id,
            generation: self.welcome.generation,
            sequence: self.heartbeat,
            message_id: Uuid::new_v4(),
            body: Body::Heartbeat,
        };
        let ack: Frame = self.exchange(&frame).await?;
        if ack.version != frame.version
            || ack.session_id != frame.session_id
            || ack.generation != frame.generation
            || ack.sequence != frame.sequence
            || ack.message_id != frame.message_id
            || ack.body != Body::HeartbeatAck
        {
            return Err(Error::Authentication);
        }
        self.last_heartbeat = Instant::now();
        self.usable = true;
        Ok(())
    }
    pub async fn keepalive(&mut self) -> Result<()> {
        if !self.usable {
            return Err(Error::Transport);
        }
        if self.last_heartbeat.elapsed().as_secs() >= 20 {
            self.beat().await?;
        }
        Ok(())
    }
    async fn request(&mut self, command: Command<'_>) -> Result<Outcome> {
        if self.last_heartbeat.elapsed().as_secs() >= 20 {
            self.beat().await?;
        }
        let sequence = self.sequence.checked_add(1).ok_or(Error::Invalid)?;
        let request = Request {
            session_id: self.welcome.session_id,
            generation: self.welcome.generation,
            sequence,
            request_id: Uuid::new_v4(),
            command,
        };
        let response: Reply = self.exchange(&request).await?;
        if response.session_id != request.session_id
            || response.generation != request.generation
            || response.sequence != request.sequence
            || response.request_id != request.request_id
        {
            return Err(Error::Authentication);
        }
        self.sequence = sequence;
        self.usable = true;
        match response.result {
            Outcome::Rejected => Err(Error::Authentication),
            other => Ok(other),
        }
    }
    pub async fn offer(&mut self, job_id: Uuid) -> Result<Offer> {
        match self.request(Command::Offer { job_id }).await? {
            Outcome::Offer(o) => {
                o.validate(&self.binding)?;
                if o.id != job_id || o.organization_id != self.principal.organization_id {
                    self.usable = false;
                    return Err(Error::Authentication);
                }
                Ok(o)
            }
            _ => {
                self.usable = false;
                Err(Error::Authentication)
            }
        }
    }
    pub async fn claim(&mut self, store: &Store, offer: &Offer) -> Result<(Lease, Instant)> {
        offer.validate(&self.binding)?;
        if store.binding(self.profile)?.as_ref() != Some(&self.binding)
            || offer.organization_id != self.principal.organization_id
            || offer.state != "pending_approval"
            || offer.dispatch_id.is_some()
        {
            return Err(Error::Authentication);
        }
        let signature = store.sign(self.profile, offer.proof_message().as_bytes())?;
        let started = Instant::now();
        match self
            .request(Command::Claim {
                job_id: offer.id,
                signature,
            })
            .await?
        {
            Outcome::Lease(lease) if !lease.dispatch_id.is_nil() && lease.expires_in == 120 => Ok((lease, started)),
            _ => {
                self.usable = false;
                Err(Error::Authentication)
            }
        }
    }
    pub async fn check(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<bool> {
        match self.request(Command::Check { job_id, dispatch_id }).await? {
            Outcome::Current => Ok(true),
            Outcome::CancelRequested => Ok(false),
            _ => {
                self.usable = false;
                Err(Error::Authentication)
            }
        }
    }
    pub async fn cancel_ack(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<Completion> {
        match self.request(Command::CancelAck { job_id, dispatch_id }).await? {
            Outcome::Completion(c) if c.state == "cancelled" => Ok(c),
            _ => {
                self.usable = false;
                Err(Error::Authentication)
            }
        }
    }
    pub(crate) async fn replay_receipt(&mut self, item: &crate::journal::UnreconciledReceipt) -> Result<()> {
        let offer = self.offer(item.identity.id).await?;
        let dispatch = offer.dispatch_id.ok_or(Error::Conflict)?;
        if !matches!(offer.state.as_str(), "claimed" | "succeeded" | "failed" | "cancelled")
            || offer.identity() != item.identity
            || offer.supervised_digest(dispatch) != item.digest
        {
            return Err(Error::Authentication);
        }
        if item.receipt.state == crate::journal::TerminalState::Cancelled {
            self.cancel_ack(item.identity.id, dispatch).await?;
        } else {
            // On the current claim the server checks grant/lease/cancellation at commit.
            // For a reconnect, terminal replay does not require the old session.
            let receipt = crate::jobs::read::wire(&item.receipt)?;
            self.complete(item.identity.id, dispatch, &receipt).await?;
        }
        Ok(())
    }
    pub async fn complete(&mut self, job_id: Uuid, dispatch_id: Uuid, receipt: &WireReceipt) -> Result<Completion> {
        match self
            .request(Command::Complete {
                job_id,
                dispatch_id,
                receipt,
            })
            .await?
        {
            Outcome::Completion(c) if c.state == receipt.state => Ok(c),
            _ => {
                self.usable = false;
                Err(Error::Authentication)
            }
        }
    }
}
