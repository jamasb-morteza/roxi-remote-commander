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
    let store = Arc::new(Store::open(root)?);
    let monitor = HostMonitor::open(store.root()).await?;
    let control = super::control::Control::bind(&store)?;
    let mut supervisor = Supervisor::default();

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
    loop {
        tokio::select! {
            _=term.recv()=>break,
            _=interrupt.recv()=>break,
            accepted=control.listener.accept()=>{
                let (mut stream,_)=accepted?;
                let request=match super::control::receive(&mut stream).await{
                    Ok(request)=>request,
                    Err(_)=>continue,
                };
                let outcome=apply_control(&store,&mut supervisor,request).await;
                let profiles=super::control::snapshot(&store,&supervisor).unwrap_or_default();
                let reply=super::control::Reply{ok:outcome.is_ok(),profiles,error:outcome.err().map(|e|e.to_string())};
                let _=super::control::respond(&mut stream,&reply).await;
            },
            _=tick.tick()=>{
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

async fn apply_control(store: &Arc<Store>, sup: &mut Supervisor, request: super::control::Request) -> Result<()> {
    use super::control::Request;
    match request {
        Request::Status => Ok(()),
        Request::Connect { profile_id: id } => {
            if sup.state(id).is_some() {
                return Err(Error::Conflict);
            }
            store.set_enabled(id, true)?;
            if let Err(e) = start_profile(store, sup, id) {
                let _ = store.set_enabled(id, false);
                return Err(e);
            }
            Ok(())
        }
        Request::Disconnect { profile_id: id } => {
            store.set_enabled(id, false)?;
            if sup.state(id).is_some() {
                sup.stop(id).await?;
            }
            Ok(())
        }
        Request::Retry { profile_id: id } => {
            if !store.enabled(id)? {
                return Err(Error::Invalid);
            }
            if sup.state(id).is_some() {
                sup.stop(id).await?;
            }
            start_profile(store, sup, id)?;
            Ok(())
        }
    }
}
