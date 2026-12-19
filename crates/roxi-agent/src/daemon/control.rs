//! Local-only control channel. No remote commands, paths or credentials.
//! - On Linux: same-UID Unix domain socket (`control.sock`, mode `0600`) with `peer_cred().uid()`.
//! - On Windows: local-only Named Pipe (`\\.\pipe\roxi-agent-<hash>`) with `reject_remote_clients(true)`.
use crate::{
    Error, Result,
    connections::supervisor::{State, Supervisor},
    profiles::Store,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(8);
// Only public DER (hex) and bounded local control metadata. Never private keys.
const LIMIT: usize = 73728;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PilotLane {
    Read,
    Mutation,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    ProfileDetails,
    #[cfg(target_os = "linux")]
    ReadPilot {
        request: super::read_pilot::Request,
    },
    #[cfg(target_os = "linux")]
    ProcessPilot {
        request: super::process_pilot::Request,
    },
    #[cfg(target_os = "linux")]
    MutationPilot {
        request: super::mutation_pilot::Request,
    },
    SwitchPilot {
        profile_id: Uuid,
        lane: PilotLane,
    },
    EnrollmentCreate {
        origin: String,
        label: String,
    },
    EnrollmentStep {
        profile_id: Uuid,
        cancel: bool,
    },
    Connect {
        profile_id: Uuid,
    },
    Disconnect {
        profile_id: Uuid,
    },
    Retry {
        profile_id: Uuid,
    },
    Certificate {
        request: super::certificates::CertificateRequest,
    },
    OwnerPolicyShow {
        profile_id: Uuid,
    },
    OwnerPolicySetFlags {
        profile_id: Uuid,
        read: bool,
        write: bool,
        process: bool,
        shell: bool,
    },
    OwnerPolicySetRoot {
        profile_id: Uuid,
        project_id: Uuid,
        workspace_id: Uuid,
        binding_id: Uuid,
        local_root: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        organization_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace_name: Option<String>,
    },
    OwnerPolicyRemoveRoot {
        profile_id: Uuid,
        binding_id: Uuid,
    },
    ListServerBindings {
        profile_id: Uuid,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileDetail {
    pub id: Uuid,
    pub label: String,
    pub origin: String,
    pub enabled: bool,
    pub state: Option<State>,
    pub cert_not_after: Option<i64>,
    pub policy: crate::profiles::OwnerPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProfileStatus {
    pub id: Uuid,
    pub enabled: bool,
    pub state: Option<State>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    pub profiles: Vec<ProfileStatus>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

async fn read_frame<T: serde::de::DeserializeOwned, S: AsyncRead + Unpin>(stream: &mut S) -> Result<T> {
    let mut buffer = Vec::new();
    timeout(WAIT, async {
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                return Err(Error::Transport);
            }
            if let Some(end) = chunk[..n].iter().position(|b| *b == b'\n') {
                if end + 1 != n || buffer.len() + end > LIMIT {
                    return Err(Error::Invalid);
                }
                buffer.extend_from_slice(&chunk[..end]);
                break;
            }
            if buffer.len() + n > LIMIT {
                return Err(Error::Capacity);
            }
            buffer.extend_from_slice(&chunk[..n]);
        }
        Ok::<(), Error>(())
    })
    .await
    .map_err(|_| Error::Transport)??;
    serde_json::from_slice(&buffer).map_err(|_| Error::Invalid)
}

async fn write_frame<T: Serialize, S: AsyncWrite + Unpin>(stream: &mut S, value: &T) -> Result<()> {
    let mut bytes = serde_json::to_vec(value).map_err(|_| Error::Invalid)?;
    if bytes.len() > LIMIT {
        return Err(Error::Capacity);
    }
    bytes.push(b'\n');
    timeout(WAIT, stream.write_all(&bytes))
        .await
        .map_err(|_| Error::Transport)??;
    Ok(())
}

pub fn snapshot(store: &Store, sup: &Supervisor) -> Result<Vec<ProfileStatus>> {
    store
        .profile_ids()?
        .into_iter()
        .map(|id| {
            Ok(ProfileStatus {
                id,
                enabled: store.enabled(id)?,
                state: sup.state(id),
            })
        })
        .collect()
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    use tokio::net::{UnixListener, UnixStream};

    pub type ControlStream = UnixStream;

    pub struct Control {
        pub listener: UnixListener,
        path: PathBuf,
    }

    impl Control {
        pub fn bind(store: &Store) -> Result<Self> {
            let path = store.root().join("control.sock");
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_socket() && m.uid() == unsafe { libc::geteuid() } => {
                    std::fs::remove_file(&path)?
                }
                Ok(_) => return Err(Error::Invalid),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            let listener = UnixListener::bind(&path)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            Ok(Self { listener, path })
        }

        pub async fn accept(&mut self) -> Result<ControlStream> {
            let (stream, _) = self.listener.accept().await?;
            Ok(stream)
        }
    }

    impl Drop for Control {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    pub async fn receive(stream: &mut ControlStream) -> Result<Request> {
        if stream.peer_cred()?.uid() != unsafe { libc::geteuid() } {
            return Err(Error::Authentication);
        }
        read_frame(stream).await
    }

    pub async fn respond(stream: &mut ControlStream, reply: &Reply) -> Result<()> {
        write_frame(stream, reply).await
    }

    pub async fn request(root: &Path, request: &Request) -> Result<Reply> {
        let m = std::fs::symlink_metadata(root)?;
        if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
            return Err(Error::Invalid);
        }
        let path = root.join("control.sock");
        let m = std::fs::symlink_metadata(&path)?;
        if !m.file_type().is_socket() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
            return Err(Error::Invalid);
        }
        let mut stream = timeout(WAIT, UnixStream::connect(path))
            .await
            .map_err(|_| Error::Transport)??;
        if stream.peer_cred()?.uid() != unsafe { libc::geteuid() } {
            return Err(Error::Authentication);
        }
        write_frame(&mut stream, request).await?;
        read_frame(&mut stream).await
    }

    pub fn is_reachable(root: &Path) -> bool {
        root.join("control.sock").exists()
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};

    pub type ControlStream = NamedPipeServer;

    fn pipe_name(root: &Path) -> Result<String> {
        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let hash = hex::encode(ring::digest::digest(
            &ring::digest::SHA256,
            canonical.to_string_lossy().as_bytes(),
        ));
        Ok(format!(r"\\.\pipe\roxi-agent-{}", &hash[..24]))
    }

    pub struct Control {
        pipe: String,
        server: NamedPipeServer,
        marker: PathBuf,
    }

    impl Control {
        pub fn bind(store: &Store) -> Result<Self> {
            let pipe = pipe_name(store.root())?;
            let server = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&pipe)?;
            let marker = store.root().join("control.pipe");
            let _ = std::fs::write(&marker, &pipe);
            Ok(Self { pipe, server, marker })
        }

        pub async fn accept(&mut self) -> Result<ControlStream> {
            self.server.connect().await?;
            let next = ServerOptions::new().reject_remote_clients(true).create(&self.pipe)?;
            Ok(std::mem::replace(&mut self.server, next))
        }
    }

    impl Drop for Control {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.marker);
        }
    }

    pub async fn receive(stream: &mut ControlStream) -> Result<Request> {
        read_frame(stream).await
    }

    pub async fn respond(stream: &mut ControlStream, reply: &Reply) -> Result<()> {
        write_frame(stream, reply).await
    }

    pub async fn request(root: &Path, request: &Request) -> Result<Reply> {
        crate::platform::check_private_dir(root)?;
        let pipe = pipe_name(root)?;
        let mut client = timeout(WAIT, async {
            loop {
                match ClientOptions::new().open(&pipe) {
                    Ok(c) => return Ok(c),
                    Err(e) if e.raw_os_error() == Some(231) => {
                        // ERROR_PIPE_BUSY: wait briefly for next server instance
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                    Err(e) => return Err(Error::Io(e)),
                }
            }
        })
        .await
        .map_err(|_| Error::Transport)??;
        write_frame(&mut client, request).await?;
        read_frame(&mut client).await
    }

    pub fn is_reachable(root: &Path) -> bool {
        root.join("control.pipe").exists()
    }
}

pub use imp::{Control, is_reachable, receive, request, respond};
