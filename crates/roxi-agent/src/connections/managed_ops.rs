//! Unified opt-in operational mTLS session (`roxi.device.ops.v1`) multiplexing
//! heartbeats, pending job discovery, and read/mutation/process commands on one socket.
use crate::{
    Error, Result,
    connections::{
        client::{self, Body, Frame, OPS_LIMIT, OPS_WAIT, Socket, Welcome},
        credentials::{Access, Principal},
        managed_process::ControlRequest,
    },
    jobs::{
        mutation::ManagedOffer as MutationOffer,
        process::ManagedOffer as ProcessOffer,
        read::{Completion, Lease, Offer as ReadOffer, WireReceipt},
    },
    profiles::{ServerBinding, Store},
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::time::timeout;
use tokio_rustls::rustls;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

pub const OPS_SUBPROTOCOL: &str = "roxi.device.ops.v1";
const MIN_FRAME_SPACING: Duration = Duration::from_millis(130);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PendingJob {
    pub job_id: Uuid,
    pub lane: String,
    pub project_id: Uuid,
    pub workspace_id: Uuid,
    pub binding_id: Uuid,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceBinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_name: Option<String>,
    pub project_id: Uuid,
    pub project_name: String,
    pub workspace_id: Uuid,
    pub workspace_name: String,
    pub binding_id: Uuid,
    pub requested_root: String,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ReadCmd<'a> {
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

#[allow(dead_code)]
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum MutationCmd<'a> {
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

#[allow(dead_code)]
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ProcessCmd<'a> {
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
#[serde(tag = "lane", content = "command", rename_all = "snake_case")]
enum OpsCommand<'a> {
    ListPending,
    ListBindings,
    Read(ReadCmd<'a>),
    Mutation(MutationCmd<'a>),
    Process(ProcessCmd<'a>),
}

#[derive(Serialize)]
struct OpsRequest<'a> {
    session_id: Uuid,
    generation: u64,
    sequence: u64,
    request_id: Uuid,
    ops: OpsCommand<'a>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case", deny_unknown_fields)]
enum ReadOutcome {
    Offer(ReadOffer),
    Lease(Lease),
    Current,
    CancelRequested,
    Completion(Completion),
    Rejected,
}

#[derive(Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case", deny_unknown_fields)]
enum MutationOutcome {
    Offer(MutationOffer),
    Lease(Lease),
    Authorized,
    Current,
    CancelRequested,
    Completion(Completion),
    Rejected,
}

#[derive(Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case", deny_unknown_fields)]
enum ProcessOutcome {
    Offer(ProcessOffer),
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

#[derive(Deserialize)]
#[serde(tag = "lane", content = "result", rename_all = "snake_case", deny_unknown_fields)]
enum OpsOutcome {
    Pending(Vec<PendingJob>),
    Bindings(Vec<DeviceBinding>),
    Read(ReadOutcome),
    Mutation(MutationOutcome),
    Process(ProcessOutcome),
    Rejected,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpsReply {
    session_id: Uuid,
    generation: u64,
    sequence: u64,
    request_id: Uuid,
    ops_result: OpsOutcome,
}

pub struct ManagedOpsSession {
    socket: Socket,
    welcome: Welcome,
    profile: Uuid,
    principal: Principal,
    binding: ServerBinding,
    heartbeat: u64,
    sequence: u64,
    last_heartbeat: Instant,
    last_frame: Instant,
    usable: bool,
}

impl ManagedOpsSession {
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
        let (socket, welcome) = client::connect_session(&origin, access.token.as_str(), tls, OPS_SUBPROTOCOL).await?;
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
        let now = Instant::now();
        let mut session = Self {
            socket,
            welcome,
            profile: id,
            principal,
            binding,
            heartbeat: 0,
            sequence: 0,
            last_heartbeat: now,
            last_frame: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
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

    pub fn binding(&self) -> &ServerBinding {
        &self.binding
    }

    async fn pace(&mut self) {
        let elapsed = self.last_frame.elapsed();
        if elapsed < MIN_FRAME_SPACING {
            tokio::time::sleep(MIN_FRAME_SPACING - elapsed).await;
        }
        self.last_frame = Instant::now();
    }

    async fn exchange<T: Serialize, R: serde::de::DeserializeOwned>(&mut self, frame: &T) -> Result<R> {
        if !self.usable {
            return Err(Error::Transport);
        }
        self.pace().await;
        let body = serde_json::to_string(frame).map_err(|_| Error::Invalid)?;
        if body.len() > OPS_LIMIT {
            return Err(Error::Capacity);
        }
        self.usable = false;
        timeout(OPS_WAIT, self.socket.send(Message::Text(body.into())))
            .await
            .map_err(|_| Error::Transport)?
            .map_err(|_| Error::Transport)?;
        let msg = loop {
            let incoming = timeout(OPS_WAIT, self.socket.next())
                .await
                .map_err(|_| Error::Transport)?
                .ok_or(Error::Transport)?
                .map_err(|_| Error::Transport)?;
            match incoming {
                Message::Ping(_) => {
                    timeout(OPS_WAIT, self.socket.flush())
                        .await
                        .map_err(|_| Error::Transport)?
                        .map_err(|_| Error::Transport)?;
                }
                Message::Pong(_) => {}
                Message::Close(_) => return Err(Error::Transport),
                Message::Text(text) => break text,
                _ => return Err(Error::Authentication),
            }
        };
        let value = serde_json::from_str(&msg).map_err(|_| Error::Authentication)?;
        self.usable = true;
        Ok(value)
    }

    pub async fn beat(&mut self) -> Result<()> {
        let sequence = self.heartbeat.checked_add(1).ok_or(Error::Invalid)?;
        let frame = Frame {
            version: 1,
            session_id: self.welcome.session_id,
            generation: self.welcome.generation,
            sequence,
            message_id: Uuid::new_v4(),
            body: Body::Heartbeat,
        };
        let ack: Frame = self.exchange(&frame).await?;
        if ack.version != 1
            || ack.session_id != frame.session_id
            || ack.generation != frame.generation
            || ack.sequence != sequence
            || ack.message_id != frame.message_id
            || ack.body != Body::HeartbeatAck
        {
            self.usable = false;
            return Err(Error::Authentication);
        }
        self.heartbeat = sequence;
        self.last_heartbeat = Instant::now();
        Ok(())
    }

    pub async fn maybe_beat(&mut self) -> Result<()> {
        let interval = Duration::from_secs(self.welcome.heartbeat_interval_secs.saturating_sub(5).max(5));
        if self.last_heartbeat.elapsed() >= interval {
            self.beat().await?;
        }
        Ok(())
    }

    async fn call(&mut self, ops: OpsCommand<'_>) -> Result<OpsOutcome> {
        self.maybe_beat().await?;
        let sequence = self.sequence.checked_add(1).ok_or(Error::Invalid)?;
        let request_id = Uuid::new_v4();
        let req = OpsRequest {
            session_id: self.welcome.session_id,
            generation: self.welcome.generation,
            sequence,
            request_id,
            ops,
        };
        let reply: OpsReply = self.exchange(&req).await?;
        if reply.session_id != self.welcome.session_id
            || reply.generation != self.welcome.generation
            || reply.sequence != sequence
            || reply.request_id != request_id
        {
            self.usable = false;
            return Err(Error::Authentication);
        }
        self.sequence = sequence;
        Ok(reply.ops_result)
    }

    pub async fn list_pending(&mut self) -> Result<Vec<PendingJob>> {
        match self.call(OpsCommand::ListPending).await? {
            OpsOutcome::Pending(jobs) => Ok(jobs),
            OpsOutcome::Rejected => Err(Error::Authentication),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn list_bindings(&mut self) -> Result<Vec<DeviceBinding>> {
        match self.call(OpsCommand::ListBindings).await? {
            OpsOutcome::Bindings(bindings) => Ok(bindings),
            OpsOutcome::Rejected => Err(Error::Authentication),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn read_offer(&mut self, job_id: Uuid) -> Result<ReadOffer> {
        match self.call(OpsCommand::Read(ReadCmd::Offer { job_id })).await? {
            OpsOutcome::Read(ReadOutcome::Offer(offer)) => {
                offer.validate(&self.binding)?;
                if offer.id != job_id || offer.organization_id != self.principal.organization_id {
                    return Err(Error::Authentication);
                }
                Ok(offer)
            }
            OpsOutcome::Read(ReadOutcome::Rejected) | OpsOutcome::Rejected => Err(Error::Authentication),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn read_claim(&mut self, store: &Store, offer: &ReadOffer) -> Result<Lease> {
        let signature = store.sign(self.profile, offer.proof_message().as_bytes())?;
        match self
            .call(OpsCommand::Read(ReadCmd::Claim {
                job_id: offer.id,
                signature,
            }))
            .await?
        {
            OpsOutcome::Read(ReadOutcome::Lease(lease)) if !lease.dispatch_id.is_nil() && lease.expires_in == 120 => {
                Ok(lease)
            }
            OpsOutcome::Read(ReadOutcome::Rejected) | OpsOutcome::Rejected => Err(Error::Conflict),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn read_check(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<bool> {
        match self
            .call(OpsCommand::Read(ReadCmd::Check { job_id, dispatch_id }))
            .await?
        {
            OpsOutcome::Read(ReadOutcome::Current) => Ok(true),
            OpsOutcome::Read(ReadOutcome::CancelRequested) => Ok(false),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn read_cancel_ack(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<Completion> {
        match self
            .call(OpsCommand::Read(ReadCmd::CancelAck { job_id, dispatch_id }))
            .await?
        {
            OpsOutcome::Read(ReadOutcome::Completion(c)) if c.state == "cancelled" => Ok(c),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn read_complete(
        &mut self,
        job_id: Uuid,
        dispatch_id: Uuid,
        receipt: &WireReceipt,
    ) -> Result<Completion> {
        match self
            .call(OpsCommand::Read(ReadCmd::Complete {
                job_id,
                dispatch_id,
                receipt,
            }))
            .await?
        {
            OpsOutcome::Read(ReadOutcome::Completion(c)) if c.state == receipt.state => Ok(c),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn mutation_offer(&mut self, job_id: Uuid) -> Result<MutationOffer> {
        match self.call(OpsCommand::Mutation(MutationCmd::Offer { job_id })).await? {
            OpsOutcome::Mutation(MutationOutcome::Offer(offer)) => {
                offer.validate(&self.binding)?;
                if offer.id != job_id || offer.organization_id != self.principal.organization_id {
                    return Err(Error::Authentication);
                }
                Ok(offer)
            }
            OpsOutcome::Mutation(MutationOutcome::Rejected) | OpsOutcome::Rejected => Err(Error::Authentication),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn mutation_claim(&mut self, store: &Store, offer: &MutationOffer) -> Result<Lease> {
        let signature = store.sign(self.profile, offer.proof_message().as_bytes())?;
        match self
            .call(OpsCommand::Mutation(MutationCmd::Claim {
                job_id: offer.id,
                signature,
            }))
            .await?
        {
            OpsOutcome::Mutation(MutationOutcome::Lease(lease))
                if !lease.dispatch_id.is_nil() && lease.expires_in == 120 =>
            {
                Ok(lease)
            }
            OpsOutcome::Mutation(MutationOutcome::Rejected) | OpsOutcome::Rejected => Err(Error::Conflict),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn mutation_authorize(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<()> {
        match self
            .call(OpsCommand::Mutation(MutationCmd::Authorize { job_id, dispatch_id }))
            .await?
        {
            OpsOutcome::Mutation(MutationOutcome::Authorized) => Ok(()),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn mutation_unknown(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<Completion> {
        match self
            .call(OpsCommand::Mutation(MutationCmd::Unknown { job_id, dispatch_id }))
            .await?
        {
            OpsOutcome::Mutation(MutationOutcome::Completion(c)) if c.state == "unknown" => Ok(c),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn mutation_complete(
        &mut self,
        job_id: Uuid,
        dispatch_id: Uuid,
        receipt: &WireReceipt,
    ) -> Result<Completion> {
        match self
            .call(OpsCommand::Mutation(MutationCmd::Complete {
                job_id,
                dispatch_id,
                receipt,
            }))
            .await?
        {
            OpsOutcome::Mutation(MutationOutcome::Completion(c))
                if c.state == receipt.state || (receipt.state == "failed" && c.state == "cancelled") =>
            {
                Ok(c)
            }
            _ => Err(Error::Authentication),
        }
    }

    pub async fn process_offer(&mut self, job_id: Uuid) -> Result<ProcessOffer> {
        match self.call(OpsCommand::Process(ProcessCmd::Offer { job_id })).await? {
            OpsOutcome::Process(ProcessOutcome::Offer(offer)) => {
                offer.validate(&self.binding)?;
                if offer.id != job_id || offer.organization_id != self.principal.organization_id {
                    return Err(Error::Authentication);
                }
                Ok(offer)
            }
            OpsOutcome::Process(ProcessOutcome::Rejected) | OpsOutcome::Rejected => Err(Error::Authentication),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn process_claim(&mut self, store: &Store, offer: &ProcessOffer) -> Result<Lease> {
        let signature = store.sign(self.profile, offer.proof_message().as_bytes())?;
        match self
            .call(OpsCommand::Process(ProcessCmd::Claim {
                job_id: offer.id,
                signature,
            }))
            .await?
        {
            OpsOutcome::Process(ProcessOutcome::Lease(lease))
                if !lease.dispatch_id.is_nil() && (120..=720).contains(&lease.expires_in) =>
            {
                Ok(lease)
            }
            OpsOutcome::Process(ProcessOutcome::Rejected) | OpsOutcome::Rejected => Err(Error::Conflict),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn process_authorize(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<()> {
        match self
            .call(OpsCommand::Process(ProcessCmd::Authorize { job_id, dispatch_id }))
            .await?
        {
            OpsOutcome::Process(ProcessOutcome::Authorized) => Ok(()),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn process_poll_control(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<ControlRequest> {
        match self
            .call(OpsCommand::Process(ProcessCmd::PollControl { job_id, dispatch_id }))
            .await?
        {
            OpsOutcome::Process(ProcessOutcome::Current) => Ok(ControlRequest::Current),
            OpsOutcome::Process(ProcessOutcome::ContinueRequested) => Ok(ControlRequest::Continue),
            OpsOutcome::Process(ProcessOutcome::StopRequested) => Ok(ControlRequest::Stop),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn process_output(
        &mut self,
        job_id: Uuid,
        dispatch_id: Uuid,
        stderr: bool,
        cursor: u32,
        data: &str,
    ) -> Result<u32> {
        match self
            .call(OpsCommand::Process(ProcessCmd::Output {
                job_id,
                dispatch_id,
                stderr,
                cursor,
                data,
            }))
            .await?
        {
            OpsOutcome::Process(ProcessOutcome::OutputAccepted { next_cursor })
                if next_cursor == cursor.saturating_add(data.len() as u32) =>
            {
                Ok(next_cursor)
            }
            _ => Err(Error::Authentication),
        }
    }

    pub async fn process_recover_output(
        &mut self,
        job_id: Uuid,
        dispatch_id: Uuid,
        stderr: bool,
        cursor: u32,
        data: &str,
    ) -> Result<u32> {
        match self
            .call(OpsCommand::Process(ProcessCmd::RecoverOutput {
                job_id,
                dispatch_id,
                stderr,
                cursor,
                data,
            }))
            .await?
        {
            OpsOutcome::Process(ProcessOutcome::OutputAccepted { next_cursor })
                if next_cursor == cursor.saturating_add(data.len() as u32) =>
            {
                Ok(next_cursor)
            }
            _ => Err(Error::Authentication),
        }
    }

    pub async fn process_unknown(&mut self, job_id: Uuid, dispatch_id: Uuid) -> Result<Completion> {
        match self
            .call(OpsCommand::Process(ProcessCmd::Unknown { job_id, dispatch_id }))
            .await?
        {
            OpsOutcome::Process(ProcessOutcome::Completion(c)) if c.state == "unknown" => Ok(c),
            _ => Err(Error::Authentication),
        }
    }

    pub async fn process_complete(
        &mut self,
        job_id: Uuid,
        dispatch_id: Uuid,
        receipt: &WireReceipt,
    ) -> Result<Completion> {
        match self
            .call(OpsCommand::Process(ProcessCmd::Complete {
                job_id,
                dispatch_id,
                receipt,
            }))
            .await?
        {
            OpsOutcome::Process(ProcessOutcome::Completion(c))
                if c.state == receipt.state || (receipt.state == "failed" && c.state == "cancelled") =>
            {
                Ok(c)
            }
            _ => Err(Error::Authentication),
        }
    }
}
