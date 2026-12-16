//! Explicit isolated fixed-recipe process session. No unsolicited execution.

#[derive(Debug, PartialEq, Eq)]
pub enum ControlRequest {
    Current,
    Continue,
    Stop,
}

#[cfg(target_os = "linux")]
mod imp {
    use super::ControlRequest;
    use crate::{
        Error, Result,
        connections::{
            client::{self, Body, Frame, LIMIT, Socket, WAIT, Welcome},
            credentials::{Access, Principal},
        },
        jobs::{
            process::ManagedOffer as Offer,
            read::{Completion, Lease, WireReceipt},
        },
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
        Authorize {
            job_id: Uuid,
            dispatch_id: Uuid,
        },
        PollControl {
            job_id: Uuid,
            dispatch_id: Uuid,
        },
        Output {
            job_id: Uuid,
            dispatch_id: Uuid,
            stderr: bool,
            cursor: u32,
            data: &'a str,
        },
        RecoverOutput {
            job_id: Uuid,
            dispatch_id: Uuid,
            stderr: bool,
            cursor: u32,
            data: &'a str,
        },
        Unknown {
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
        Authorized,
        ContinueRequested,
        StopRequested,
        OutputAccepted { next_cursor: u32 },
        Current,
        CancelRequested,
        Completion(Completion),
        Rejected,
    }

    pub struct ManagedProcessSession {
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
    use crate::connections::managed_mutation::local_origin;
    impl ManagedProcessSession {
        /// Explicit local operator entry point; no production profile rotation.
        pub async fn open_local(store: &Store, id: Uuid) -> Result<Self> {
            let cfg = store.managed_config(id)?.ok_or(Error::Authentication)?;
            let origin = cfg.gateway_origin.clone().unwrap_or(store.load(id)?.origin);
            if store.enabled(id)? || !local_origin(&origin) || !local_origin(&cfg.issuer_origin) {
                return Err(Error::Authentication);
            }
            let tls = crate::connections::tls::profile_tls(store, id)?;
            let issuer = crate::connections::credentials::CredentialClient::new(&cfg.issuer_origin, (*tls).clone())?;
            let access = issuer.refresh_managed(store, id).await?;
            Self::connect(store, id, &access, tls).await
        }

        pub async fn connect(store: &Store, id: Uuid, access: &Access, tls: Arc<rustls::ClientConfig>) -> Result<Self> {
            let cfg = store.managed_config(id)?.ok_or(Error::Authentication)?;
            let binding = store.binding(id)?.ok_or(Error::Authentication)?;
            if store.enabled(id)?
                || binding.profile_id != access.principal.profile_id
                || binding.device_id != access.principal.device_id
                || cfg.organization_id != access.principal.organization_id
                || access.principal.generation <= 0
                || access.principal.user_id <= 0
                || store.tls_status(id)?.is_none()
            {
                return Err(Error::Authentication);
            }
            let origin = cfg.gateway_origin.unwrap_or(store.load(id)?.origin);
            if !local_origin(&origin) || !local_origin(&cfg.issuer_origin) {
                return Err(Error::Authentication);
            }

            let (socket, welcome) =
                client::connect_session(&origin, access.token.as_str(), tls, "roxi.device.process.v1").await?;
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
            if store.enabled(self.profile)?
                || store.binding(self.profile)?.as_ref() != Some(&self.binding)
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
            let result = timeout(
                std::time::Duration::from_secs(2),
                self.request(Command::Check { job_id, dispatch_id }),
            )
            .await;
            let result = match result {
                Ok(r) => r?,
                Err(_) => {
                    self.usable = false;
                    return Err(Error::Transport);
                }
            };
            match result {
                Outcome::Current => Ok(true),
                Outcome::CancelRequested => Ok(false),
                _ => Err(Error::Authentication),
            }
        }
        pub async fn authorize(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<()> {
            let result = timeout(
                std::time::Duration::from_secs(2),
                self.request(Command::Authorize { job_id, dispatch_id }),
            )
            .await;
            let result = match result {
                Ok(r) => r?,
                Err(_) => {
                    self.usable = false;
                    return Err(Error::Transport);
                }
            };
            match result {
                Outcome::Authorized => Ok(()),
                _ => Err(Error::Authentication),
            }
        }
        pub async fn poll_control(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<ControlRequest> {
            match timeout(
                std::time::Duration::from_secs(2),
                self.request(Command::PollControl { job_id, dispatch_id }),
            )
            .await
            {
                Ok(Ok(Outcome::Current)) => Ok(ControlRequest::Current),
                Ok(Ok(Outcome::ContinueRequested)) => Ok(ControlRequest::Continue),
                Ok(Ok(Outcome::StopRequested)) => Ok(ControlRequest::Stop),
                Ok(Err(e)) => Err(e),
                _ => {
                    self.usable = false;
                    Err(Error::Transport)
                }
            }
        }

        pub async fn append_output(&mut self, job_id: Uuid, dispatch_id: Uuid, cursor: u32, data: &str) -> Result<()> {
            self.append_stream(job_id, dispatch_id, false, cursor, data).await
        }
        pub async fn append_stream(
            &mut self,
            job_id: Uuid,
            dispatch_id: Uuid,
            stderr: bool,
            cursor: u32,
            data: &str,
        ) -> Result<()> {
            if data.is_empty() || data.len() > crate::jobs::process::EXECUTABLE_CHUNK_BYTES {
                return Err(Error::Invalid);
            }
            let end = cursor.checked_add(data.len() as u32).ok_or(Error::Invalid)?;
            match timeout(
                std::time::Duration::from_secs(2),
                self.request(Command::Output {
                    job_id,
                    dispatch_id,
                    stderr,
                    cursor,
                    data,
                }),
            )
            .await
            {
                Ok(Ok(Outcome::OutputAccepted { next_cursor })) if next_cursor == end => Ok(()),
                Ok(Err(e)) => Err(e),
                _ => {
                    self.usable = false;
                    Err(Error::Transport)
                }
            }
        }

        pub(crate) async fn recover_stream(
            &mut self,
            job_id: Uuid,
            dispatch_id: Uuid,
            stderr: bool,
            cursor: u32,
            data: &str,
        ) -> Result<bool> {
            if data.is_empty() || data.len() > crate::jobs::process::EXECUTABLE_CHUNK_BYTES {
                return Err(Error::Invalid);
            }
            let end = cursor.checked_add(data.len() as u32).ok_or(Error::Invalid)?;
            match timeout(
                std::time::Duration::from_secs(2),
                self.request(Command::RecoverOutput {
                    job_id,
                    dispatch_id,
                    stderr,
                    cursor,
                    data,
                }),
            )
            .await
            {
                Ok(Ok(Outcome::OutputAccepted { next_cursor })) if next_cursor == end => Ok(true),
                Ok(Err(Error::Authentication)) if self.usable => Ok(false),
                Ok(Err(e)) => Err(e),
                _ => {
                    self.usable = false;
                    Err(Error::Transport)
                }
            }
        }
        pub async fn unknown(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<Completion> {
            match self.request(Command::Unknown { job_id, dispatch_id }).await? {
                Outcome::Completion(c) if c.state == "unknown" => Ok(c),
                _ => Err(Error::Authentication),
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
        pub async fn complete(&mut self, job_id: Uuid, dispatch_id: Uuid, receipt: &WireReceipt) -> Result<Completion> {
            match self
                .request(Command::Complete {
                    job_id,
                    dispatch_id,
                    receipt,
                })
                .await?
            {
                Outcome::Completion(c)
                    if c.state == receipt.state || (receipt.state == "failed" && c.state == "cancelled") =>
                {
                    Ok(c)
                }
                _ => {
                    self.usable = false;
                    Err(Error::Authentication)
                }
            }
        }
    }
}
#[cfg(target_os = "linux")]
pub use imp::ManagedProcessSession;
