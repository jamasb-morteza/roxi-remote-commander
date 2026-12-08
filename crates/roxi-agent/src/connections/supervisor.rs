use crate::{Error, Result};
use std::{collections::BTreeMap, future::Future, time::Duration};
use tokio::{sync::watch, task::JoinHandle};
use uuid::Uuid;
pub use zeroize::Zeroizing;
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Connecting,
    Online,
    Backoff,
    Stopped,
    AuthenticationRejected,
}
#[derive(Default)]
pub struct Backoff {
    failures: u32,
}
impl Backoff {
    pub fn next_delay(&mut self, entropy: u64) -> Duration {
        let max = 2u64.pow(self.failures.min(6)).min(60);
        self.failures = self.failures.saturating_add(1);
        let min = (max / 2).max(1);
        Duration::from_secs(min + entropy % (max - min + 1))
    }
    pub fn reset(&mut self) {
        self.failures = 0
    }
}
struct Task {
    stop: watch::Sender<bool>,
    state: watch::Receiver<State>,
    handle: JoinHandle<()>,
}
#[derive(Default)]
pub struct Supervisor {
    tasks: BTreeMap<Uuid, Task>,
}
impl Supervisor {
    pub fn start<F, Fut>(&mut self, profile: Uuid, mut connect: F) -> Result<()>
    where
        F: FnMut() -> Fut + Send + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.start_with_status(profile, move |_| connect())
    }
    pub fn start_with_status<F, Fut>(&mut self, profile: Uuid, mut connect: F) -> Result<()>
    where
        F: FnMut(watch::Sender<State>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        if profile.is_nil() || self.tasks.contains_key(&profile) {
            return Err(Error::Conflict);
        }
        if self.tasks.len() >= 32 {
            return Err(Error::Capacity);
        }
        let (stop, mut stop_rx) = watch::channel(false);
        let (state, rx) = watch::channel(State::Connecting);
        let handle = tokio::spawn(async move {
            let mut backoff = Backoff::default();
            loop {
                if *stop_rx.borrow() {
                    break;
                }
                state.send_replace(State::Connecting);
                let result = tokio::select! {_ = stop_rx.changed()=>break,r=connect(state.clone())=>r};
                if *state.borrow() == State::Online {
                    backoff.reset();
                }
                match result {
                    Err(Error::Authentication) => {
                        state.send_replace(State::AuthenticationRejected);
                        return;
                    }
                    Ok(()) => backoff.reset(),
                    _ => {}
                }
                state.send_replace(State::Backoff);
                let entropy = Uuid::new_v4().as_u128() as u64;
                let delay = backoff.next_delay(entropy);
                tokio::select! {_ = stop_rx.changed()=>break,_=tokio::time::sleep(delay)=>{}}
            }
            state.send_replace(State::Stopped);
        });
        self.tasks.insert(
            profile,
            Task {
                stop,
                state: rx,
                handle,
            },
        );
        Ok(())
    }
    pub fn start_with_renewal<R, Rfut, C, Cfut>(&mut self, profile: Uuid, mut renew: R, mut connect: C) -> Result<()>
    where
        R: FnMut() -> Rfut + Send + 'static,
        Rfut: Future<Output = Result<Zeroizing<String>>> + Send + 'static,
        C: FnMut(Zeroizing<String>, watch::Sender<State>) -> Cfut + Send + 'static,
        Cfut: Future<Output = Result<()>> + Send + 'static,
    {
        if profile.is_nil() || self.tasks.contains_key(&profile) {
            return Err(Error::Conflict);
        }
        if self.tasks.len() >= 32 {
            return Err(Error::Capacity);
        }
        let (stop, mut stop_rx) = watch::channel(false);
        let (state, rx) = watch::channel(State::Connecting);
        let handle = tokio::spawn(async move {
            let mut backoff = Backoff::default();
            loop {
                if *stop_rx.borrow() {
                    break;
                }
                state.send_replace(State::Connecting);
                let token = match tokio::select! {
                    _ = stop_rx.changed() => break,
                    r = renew() => r,
                } {
                    Ok(token) => token,
                    Err(Error::Authentication) => {
                        state.send_replace(State::AuthenticationRejected);
                        return;
                    }
                    Err(_) => {
                        state.send_replace(State::Backoff);
                        let entropy = Uuid::new_v4().as_u128() as u64;
                        let delay = backoff.next_delay(entropy);
                        tokio::select! {
                            _ = stop_rx.changed() => break,
                            _ = tokio::time::sleep(delay) => {}
                        }
                        continue;
                    }
                };
                let result = tokio::select! {
                    _ = stop_rx.changed() => break,
                    r = connect(token, state.clone()) => r,
                };
                if *state.borrow() == State::Online {
                    backoff.reset();
                }
                match result {
                    Err(Error::Authentication) => {
                        state.send_replace(State::AuthenticationRejected);
                        return;
                    }
                    Ok(()) => backoff.reset(),
                    _ => {}
                }
                state.send_replace(State::Backoff);
                let entropy = Uuid::new_v4().as_u128() as u64;
                let delay = backoff.next_delay(entropy);
                tokio::select! {
                    _ = stop_rx.changed() => break,
                    _ = tokio::time::sleep(delay) => {}
                }
            }
            state.send_replace(State::Stopped);
        });
        self.tasks.insert(
            profile,
            Task {
                stop,
                state: rx,
                handle,
            },
        );
        Ok(())
    }
    pub fn state(&self, profile: Uuid) -> Option<State> {
        self.tasks.get(&profile).map(|t| *t.state.borrow())
    }
    pub fn watch(&self, profile: Uuid) -> Option<watch::Receiver<State>> {
        self.tasks.get(&profile).map(|t| t.state.clone())
    }
    pub async fn stop(&mut self, profile: Uuid) -> Result<()> {
        let task = self.tasks.remove(&profile).ok_or(Error::Invalid)?;
        task.stop.send_replace(true);
        task.handle.await.map_err(|_| Error::Transport)?;
        Ok(())
    }
}
impl Drop for Supervisor {
    fn drop(&mut self) {
        for (_, task) in std::mem::take(&mut self.tasks) {
            task.handle.abort()
        }
    }
}
