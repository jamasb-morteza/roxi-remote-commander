//! Local foreground daemon suitable for a user systemd service. No incoming network or job execution.
use crate::{
    Error, Result,
    connections::{
        client::heartbeat_session_with_status,
        credentials::CredentialClient,
        supervisor::{State, Supervisor},
        tls::profile_tls,
    },
    daemon::HostMonitor,
    profiles::Store,
    resources,
};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::{
    signal::unix::{SignalKind, signal},
    time::{MissedTickBehavior, interval},
};
use uuid::Uuid;
pub async fn run(root: &Path) -> Result<()> {
    run_inner(root, false, None, false, false, std::future::pending()).await
}
/// Explicit development pilot. Normal daemon never enables this lane.
pub async fn run_read_pilot(root: &Path) -> Result<()> {
    run_read_pilot_until(root, std::future::pending()).await
}
pub async fn run_read_pilot_until(root: &Path, shutdown: impl std::future::Future<Output = ()>) -> Result<()> {
    run_inner(root, true, None, false, false, shutdown).await
}
pub async fn run_isolated_read_pilot(
    root: &Path,
    binary: &Path,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<()> {
    run_inner(root, true, Some(binary), false, false, shutdown).await
}
/// Explicit isolated read/write daemon, never the ordinary production service.
pub async fn run_isolated_mutation_pilot(
    root: &Path,
    binary: &Path,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<()> {
    run_inner(root, true, Some(binary), true, false, shutdown).await
}
/// Explicit Linux development daemon; fixed local-consent recipe only.
pub async fn run_isolated_process_pilot(
    root: &Path,
    binary: &Path,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<()> {
    run_inner(root, true, Some(binary), true, true, shutdown).await
}
async fn run_inner(
    root: &Path,
    pilot_enabled: bool,
    native_binary: Option<&Path>,
    mutation_enabled: bool,
    process_enabled: bool,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<()> {
    tokio::pin!(shutdown);
    let store = Arc::new(Store::open(root)?);
    let monitor = HostMonitor::open(store.root()).await?;
    let control = super::control::Control::bind(&store)?;
    let mut supervisor = Supervisor::default();
    let mut pilot = super::read_pilot::Pilot::default();
    let mut mutations = super::mutation_pilot::Pilot::default();
    let mut processes = super::process_pilot::Pilot::default();
    let mut enrollments = super::enrollment::Tasks::default();
    let mut execution = crate::jobs::supervisor::ReadSupervisor::daemon_owner(store.clone())?;
    if let Some(binary) = native_binary {
        execution.enable_native(binary)?;
        if mutation_enabled {
            execution.enable_mutations(binary)?;
        }
        if process_enabled {
            execution.enable_process_pilot(binary)?;
        }
    }
    for id in execution.recover_existing().await? {
        eprintln!(
            "{}",
            serde_json::json!({"event":"execution_journal_rejected","profile_id":id})
        );
    }

    for id in execution.recover_existing_mutations().await? {
        eprintln!(
            "{}",
            serde_json::json!({"event":"mutation_journal_rejected","profile_id":id})
        );
    }
    for id in execution.recover_existing_processes().await? {
        eprintln!(
            "{}",
            serde_json::json!({"event":"process_journal_rejected","profile_id":id})
        );
    }
    for id in store.profile_ids()? {
        match start_profile(&store, &mut supervisor, id) {
            Ok(true) => {}
            Ok(false) => {}
            Err(_) => eprintln!(
                "{}",
                serde_json::json!({"event":"profile_configuration_rejected","profile_id":id})
            ),
        }
    }
    let mut term = signal(SignalKind::terminate()).map_err(|_| Error::Transport)?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(|_| Error::Transport)?;
    let mut tick = interval(Duration::from_secs(5));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut monitor_degraded = false;
    let mut pilot_tick = interval(Duration::from_millis(100));
    pilot_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _=&mut shutdown=>break,
            _=term.recv()=>break,
            _=interrupt.recv()=>break,
            accepted=control.listener.accept()=>{
                let (mut stream,_)=accepted?;
                let request=match super::control::receive(&mut stream).await{
                    Ok(request)=>request,
                    Err(_)=>continue,
                };
                let outcome=match request {
                    super::control::Request::ReadPilot{request} if pilot_enabled && supervisor.state(request.profile()).is_none() && !enrollments.busy(request.profile()) && !mutations.owns(request.profile()) && !processes.owns(request.profile())=>{
                        pilot.control(&store,&mut execution,request).await.map(Some)
                    },
                    super::control::Request::ReadPilot{..}=>Err(Error::Authentication),
                    super::control::Request::MutationPilot{request} if mutation_enabled && supervisor.state(request.profile()).is_none() && !enrollments.busy(request.profile()) && !pilot.owns(request.profile()) && !processes.owns(request.profile())=>{
                        mutations.control(&store,&mut execution,request).await.map(Some)
                    },
                    super::control::Request::MutationPilot{..}=>Err(Error::Authentication),
                    super::control::Request::ProcessPilot{request} if process_enabled && supervisor.state(request.profile()).is_none()
                        && !enrollments.busy(request.profile()) && !pilot.owns(request.profile()) && !mutations.owns(request.profile())=>{
                        processes.control(&store,&mut execution,request).map(Some)
                    },
                    super::control::Request::ProcessPilot{..}=>Err(Error::Authentication),
                    super::control::Request::SwitchPilot{profile_id,lane} if mutation_enabled
                        && supervisor.state(profile_id).is_none() && !enrollments.busy(profile_id) && !processes.owns(profile_id)=>{
                        async {
                            if store.enabled(profile_id)?{return Err(Error::Authentication);}
                            use super::control::PilotLane;
                            match lane{
                                PilotLane::Read if !pilot.owns(profile_id)=>{
                                    mutations.release_idle(profile_id,&execution)?;
                                    pilot.control(&store,&mut execution,super::read_pilot::Request::Open{profile_id}).await.map(Some)
                                },
                                PilotLane::Mutation if !mutations.owns(profile_id)=>{
                                    pilot.release_idle(profile_id)?;
                                    mutations.control(&store,&mut execution,super::mutation_pilot::Request::Open{profile_id}).await.map(Some)
                                },
                                _=>Err(Error::Conflict)
                            }
                        }.await
                    },
                    super::control::Request::SwitchPilot{..}=>Err(Error::Authentication),
                    request=>apply_control(&store,&mut supervisor,&mut enrollments,&mut execution,&pilot,&mutations,&processes,request).await,
                };
                let profiles=super::control::snapshot(&store,&supervisor).unwrap_or_default();
                let reply=match outcome {
                    Ok(data)=>super::control::Reply{ok:true,profiles,error:None,data},
                    Err(e)=>super::control::Reply{ok:false,profiles,error:Some(e.to_string()),data:None}
                };
                let _=super::control::respond(&mut stream,&reply).await;
            },
            _=pilot_tick.tick(), if pilot_enabled=>{
                mutations.tick(&mut execution).await;
                processes.tick(&execution).await;
                if pilot.tick(&mut execution).await.is_err(){
                    eprintln!("{}",serde_json::json!({"event":"read_pilot_fenced"}));
                    pilot.stop(&mut execution).await;
                    execution.shutdown().await?;
                    break;
                }
            },
            _=tick.tick()=>{
                for id in store.profile_ids()? {
                    if supervisor.state(id) == Some(State::AuthenticationRejected) { execution.revoke(id); }
                }
                // The live gateway has no job delivery lane yet. Never dispatch
                // unsolicited remote work. Recover and own journals in this process.
                let result=async {let sample=resources::sample_own(store.root())?;monitor.record(sample,2*1024*1024*1024,256*1024*1024).await}.await;
                match result{
                    Ok(seq)=>{
                        if monitor_degraded{eprintln!("{}",serde_json::json!({"event":"monitor_recovered"}));monitor_degraded=false;}
                        let profiles=super::control::snapshot(&store,&supervisor).unwrap_or_default();
                        let online=profiles.iter().filter(|p|p.state==Some(State::Online)).count();
                        println!("{}",serde_json::json!({"event":"monitor_sample","sequence":seq,"enabled_profiles":profiles.iter().filter(|p|p.enabled).count(),"online_profiles":online,"remote_execution_enabled":false}));
                    },
                    Err(_)=>{if !monitor_degraded{eprintln!("{}",serde_json::json!({"event":"monitor_degraded","remote_execution_enabled":false}));monitor_degraded=true;}}
                }

            }
        }
    }
    pilot.stop(&mut execution).await;
    mutations.stop(&execution).await;
    processes.stop(&execution).await;
    enrollments.stop().await;
    execution.shutdown().await?;
    for id in store.profile_ids()? {
        if supervisor.state(id).is_some() {
            supervisor.stop(id).await?;
        }
    }
    monitor.close().await;
    Ok(())
}

fn start_profile(store: &Arc<Store>, supervisor: &mut Supervisor, id: Uuid) -> Result<bool> {
    let p = store.load(id)?;
    if !store.enabled(id)? {
        return Ok(false);
    }
    if let Some(config) = store.managed_config(id)? {
        let origin = config.gateway_origin.clone().unwrap_or(p.origin);
        let local = store.clone();
        supervisor.start_with_status(id, move |status| {
            let local = local.clone();
            let origin = origin.clone();
            let config = config.clone();
            async move {
                let renewed = crate::connections::managed_tls::ensure_certificate(&local, id).await?;
                if renewed {
                    println!("{}", serde_json::json!({"event":"certificate_renewed","profile_id":id}));
                }
                let tls = profile_tls(&local, id)?;
                let client = CredentialClient::new(&config.issuer_origin, (*tls).clone())?;
                let access = client.refresh_managed(&local, id).await?;
                tokio::select! {
                    r=heartbeat_session_with_status(&origin,access.token.as_str(),tls,Some(status))=>r,
                    _=tokio::time::sleep(Duration::from_secs(u64::from(access.expires_in.saturating_sub(60))))=>Ok(())
                }
            }
        })?;
        return Ok(true);
    }
    let tls = profile_tls(store, id)?;
    let credentials = Arc::new(CredentialClient::new(&p.origin, (*tls).clone())?);
    let origin = p.origin;
    let local = store.clone();
    supervisor.start_with_status(id, move |status| {
        let credentials = credentials.clone();
        let tls = tls.clone();
        let local = local.clone();
        let origin = origin.clone();
        async move {
            let access = credentials.refresh(&local, id).await?;
            tokio::select! {
                r=heartbeat_session_with_status(&origin,access.token.as_str(),tls,Some(status))=>r,
                _=tokio::time::sleep(Duration::from_secs(u64::from(access.expires_in.saturating_sub(60))))=>Ok(())
            }
        }
    })?;
    Ok(true)
}

async fn apply_control(
    store: &Arc<Store>,
    sup: &mut Supervisor,
    enrollments: &mut super::enrollment::Tasks,
    execution: &mut crate::jobs::supervisor::ReadSupervisor,
    pilot: &super::read_pilot::Pilot,
    mutations: &super::mutation_pilot::Pilot,
    processes: &super::process_pilot::Pilot,
    request: super::control::Request,
) -> Result<Option<serde_json::Value>> {
    use super::control::Request;
    match request {
        Request::Status => Ok(None),
        Request::ProfileDetails => {
            let details: Vec<super::control::ProfileDetail> = store
                .profile_ids()?
                .into_iter()
                .filter_map(|id| {
                    let p = store.load(id).ok()?;
                    let enabled = store.enabled(id).ok()?;
                    let cert_not_after = store.tls_expiry(id).ok().flatten().map(|e| e.not_after);
                    let policy = store.owner_policy(id).unwrap_or_default();
                    let device_id = store.binding(id).ok().flatten().map(|b| b.device_id);
                    let organization_id = store.managed_config(id).ok().flatten().map(|c| c.organization_id);
                    Some(super::control::ProfileDetail {
                        id,
                        label: p.label,
                        origin: p.origin,
                        enabled,
                        state: sup.state(id),
                        cert_not_after,
                        policy,
                        device_id,
                        organization_id,
                    })
                })
                .collect();
            Ok(Some(serde_json::to_value(details).map_err(|_| Error::Invalid)?))
        }
        Request::ReadPilot { .. }
        | Request::MutationPilot { .. }
        | Request::ProcessPilot { .. }
        | Request::SwitchPilot { .. }
        | Request::OwnerPolicyShow { .. }
        | Request::OwnerPolicySetFlags { .. }
        | Request::OwnerPolicySetRoot { .. }
        | Request::OwnerPolicyRemoveRoot { .. }
        | Request::ListServerBindings { .. } => Err(Error::Authentication),
        Request::EnrollmentCreate { origin, label } => {
            let p = store.create(&origin, &label)?;
            Ok(Some(serde_json::json!({"profile_id":p.id})))
        }
        Request::EnrollmentStep { profile_id, cancel } => {
            if pilot.owns(profile_id)
                || mutations.owns(profile_id)
                || processes.owns(profile_id)
                || sup.state(profile_id).is_some()
                || store.enabled(profile_id)?
            {
                return Err(Error::Conflict);
            }
            let step = enrollments.step(store, profile_id, cancel).await?;
            Ok(Some(serde_json::to_value(step).map_err(|_| Error::Invalid)?))
        }
        Request::Connect { profile_id: id } => {
            if pilot.owns(id)
                || mutations.owns(id)
                || processes.owns(id)
                || sup.state(id).is_some()
                || enrollments.busy(id)
            {
                return Err(Error::Conflict);
            }
            store.set_enabled(id, true)?;
            if let Err(e) = start_profile(store, sup, id) {
                let _ = store.set_enabled(id, false);
                return Err(e);
            }
            Ok(None)
        }
        Request::Disconnect { profile_id: id } => {
            if pilot.owns(id) || mutations.owns(id) || processes.owns(id) {
                return Err(Error::Conflict);
            }
            store.set_enabled(id, false)?;
            execution.cancel_profile(id);
            if sup.state(id).is_some() {
                sup.stop(id).await?;
            }
            Ok(None)
        }
        Request::Retry { profile_id: id } => {
            if pilot.owns(id) || mutations.owns(id) || processes.owns(id) {
                return Err(Error::Conflict);
            }
            if !store.enabled(id)? {
                return Err(Error::Invalid);
            }
            if sup.state(id).is_some() {
                sup.stop(id).await?;
            }
            start_profile(store, sup, id)?;
            Ok(None)
        }
        Request::Certificate { request } => {
            if pilot.owns(request.profile_id())
                || mutations.owns(request.profile_id())
                || processes.owns(request.profile_id())
                || enrollments.busy(request.profile_id())
            {
                return Err(Error::Conflict);
            }
            // Validate and durably activate first. Failure must not stop a working connection.
            let data = request.execute(store)?;
            if let Some(id) = request.activation_target() {
                if sup.state(id).is_some() {
                    sup.stop(id).await?;
                }
                if store.enabled(id)? {
                    start_profile(store, sup, id)?;
                }
            }
            // Use an explicit envelope, so an absent active certificate remains a JSON null.
            Ok(Some(serde_json::json!({"certificate":data})))
        }
    }
}
