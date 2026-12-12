// QA-only, fixed destination byte relays. No TLS termination or credentials.
use std::{
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream, UnixListener, UnixStream},
    sync::Semaphore,
    task::JoinSet,
};

pub struct NetworkRelays(JoinSet<()>);

impl NetworkRelays {
    pub async fn start(root: &Path) -> Self {
        let links = root.join("links");
        std::fs::create_dir(&links).unwrap();
        let db = links.join("db");
        std::fs::create_dir(&db).unwrap();
        // These mount roots are traversable by mapped container UIDs.
        // All host paths remain underneath the harness's private 0700 root.
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o755)).unwrap();
        let listener = UnixListener::bind(db.join("db.sock")).unwrap();
        std::fs::set_permissions(db.join("db.sock"), std::fs::Permissions::from_mode(0o666)).unwrap();
        let mut tasks = JoinSet::new();
        tasks.spawn(database(listener));
        for role in [
            "roxi_qa_issuer",
            "roxi_qa_gateway",
            "roxi_qa_web",
            "roxi_qa_mcp",
            "ingress",
        ] {
            let dir = links.join(role);
            std::fs::create_dir(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        }
        // Only these three loopback endpoints are published to the host.
        // The private application backends have no host TCP listener.
        for (role, port) in [
            ("roxi_qa_issuer", 55447),
            ("roxi_qa_gateway", 55448),
            ("ingress", 55445),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
            tasks.spawn(inbound(listener, links.join(role).join("in.sock")));
        }
        println!("QA network relays ready: fixed DB socket and three loopback ingress listeners");
        Self(tasks)
    }
    pub async fn stop(mut self) {
        self.0.shutdown().await;
    }
}

async fn transfer<A: AsyncRead + AsyncWrite + Unpin, B: AsyncRead + AsyncWrite + Unpin>(
    mut a: A,
    mut b: B,
) -> io::Result<()> {
    tokio::io::copy_bidirectional(&mut a, &mut b).await?;
    Ok(())
}
async fn database(listener: UnixListener) {
    let limit = Arc::new(Semaphore::new(64));
    let mut tasks = JoinSet::new();
    loop {
        while tasks.try_join_next().is_some() {}
        let Ok((socket, _)) = listener.accept().await else {
            break;
        };
        let Ok(permit) = limit.clone().try_acquire_owned() else {
            continue;
        };
        tasks.spawn(async move {
            let _permit = permit;
            if let Ok(db) = TcpStream::connect(("127.0.0.1", 55440)).await {
                let _ = transfer(socket, db).await;
            }
        });
    }
}
async fn inbound(listener: TcpListener, path: PathBuf) {
    let limit = Arc::new(Semaphore::new(64));
    let mut tasks = JoinSet::new();
    loop {
        while tasks.try_join_next().is_some() {}
        let Ok((socket, _)) = listener.accept().await else {
            break;
        };
        let Ok(permit) = limit.clone().try_acquire_owned() else {
            continue;
        };
        let path = path.clone();
        tasks.spawn(async move {
            let _permit = permit;
            if let Ok(target) = UnixStream::connect(path).await {
                let _ = transfer(socket, target).await;
            }
        });
    }
}
