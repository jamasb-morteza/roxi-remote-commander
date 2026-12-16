use crate::{Error, Result, platform};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: Uuid,
    pub origin: String,
    pub label: String,
    pub public_key: String,
}
pub struct Store {
    root: PathBuf,
    _lock: File,
}
pub(super) fn check_dir(path: &Path) -> Result<()> {
    platform::check_private_dir(path)
}
pub(super) fn read_private(path: &Path, max: usize) -> Result<Vec<u8>> {
    platform::read_private(path, max)
}
pub(super) fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    platform::write_new_private(path, bytes)
}

fn origin(value: &str) -> Result<String> {
    let u = Url::parse(value).map_err(|_| Error::Invalid)?;
    if u.scheme() != "https"
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.path() != "/"
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err(Error::Invalid);
    }
    Ok(u.origin().ascii_serialization())
}
impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        if !root.is_absolute() {
            return Err(Error::Invalid);
        }
        platform::ensure_private_dir(root)?;
        let lock = platform::open_private_file(&root.join("store.lock"), true, true)?;
        platform::lock_exclusive_nonblocking(&lock)?;

        let profiles = root.join("profiles");
        platform::ensure_private_dir(&profiles)?;
        let install = root.join("installation");
        if !install.exists() {
            match write_new(&install, Uuid::new_v4().to_string().as_bytes()) {
                Ok(()) => {}
                Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        let s = Self {
            root: root.into(),
            _lock: lock,
        };
        s.installation_id()?;
        Ok(s)
    }
    pub fn installation_id(&self) -> Result<Uuid> {
        let b = read_private(&self.root.join("installation"), 36)?;
        Uuid::parse_str(std::str::from_utf8(&b).map_err(|_| Error::Invalid)?).map_err(|_| Error::Invalid)
    }
    pub fn create(&self, server: &str, label: &str) -> Result<Profile> {
        let origin = origin(server)?;
        let label = label.trim();
        if label.is_empty() || label.chars().count() > 120 || label.chars().any(char::is_control) {
            return Err(Error::Invalid);
        }
        if self.list()?.len() >= 32 {
            return Err(Error::Capacity);
        }
        let id = Uuid::new_v4();
        let dir = self.profile_dir(id);
        platform::create_private_dir(&dir)?;
        let result = (|| {
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| Error::Invalid)?;
            let bytes = Zeroizing::new(pkcs8.as_ref().to_vec());
            let key = Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| Error::Invalid)?;
            let profile = Profile {
                id,
                origin,
                label: label.into(),
                public_key: hex::encode(key.public_key().as_ref()),
            };
            write_new(&dir.join("identity.pkcs8"), &bytes)?;
            write_new(
                &dir.join("profile.json"),
                &serde_json::to_vec(&profile).map_err(|_| Error::Invalid)?,
            )?;
            platform::sync_dir(&dir)?;
            platform::sync_dir(&self.root.join("profiles"))?;
            Ok(profile)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        result
    }
    pub fn profile_dir(&self, id: Uuid) -> PathBuf {
        self.root.join("profiles").join(id.to_string())
    }
    pub fn load(&self, id: Uuid) -> Result<Profile> {
        let dir = self.profile_dir(id);
        check_dir(&dir)?;
        let p: Profile =
            serde_json::from_slice(&read_private(&dir.join("profile.json"), 4096)?).map_err(|_| Error::Invalid)?;
        if p.id != id || origin(&p.origin)? != p.origin {
            return Err(Error::Invalid);
        }
        Ok(p)
    }
    pub fn profile_ids(&self) -> Result<Vec<Uuid>> {
        check_dir(&self.root.join("profiles"))?;
        let mut ids = Vec::new();
        for e in fs::read_dir(self.root.join("profiles"))? {
            let e = e?;
            let id = Uuid::parse_str(&e.file_name().to_string_lossy()).map_err(|_| Error::Invalid)?;
            ids.push(id);
            if ids.len() > 32 {
                return Err(Error::Capacity);
            }
        }
        ids.sort();
        Ok(ids)
    }
    pub fn list(&self) -> Result<Vec<Profile>> {
        self.profile_ids()?.into_iter().map(|id| self.load(id)).collect()
    }
    pub fn sign(&self, id: Uuid, message: &[u8]) -> Result<String> {
        let p = self.load(id)?;
        let bytes = Zeroizing::new(read_private(&self.profile_dir(id).join("identity.pkcs8"), 256)?);
        let k = Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| Error::Invalid)?;
        if hex::encode(k.public_key().as_ref()) != p.public_key {
            return Err(Error::Invalid);
        }
        Ok(hex::encode(k.sign(message).as_ref()))
    }
}

/// Remote identifiers returned by the explicitly approved claim flow, bound to this local profile.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ServerBinding {
    pub profile_id: Uuid,
    pub device_id: Uuid,
    pub installation_id: Uuid,
}
impl ServerBinding {
    fn validate(&self) -> Result<()> {
        if [self.profile_id, self.device_id, self.installation_id]
            .iter()
            .any(Uuid::is_nil)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}
impl Store {
    pub fn binding(&self, id: Uuid) -> Result<Option<ServerBinding>> {
        self.load(id)?;
        let path = self.profile_dir(id).join("server-binding.json");
        match read_private(&path, 4096) {
            Ok(bytes) => {
                let binding: ServerBinding = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
                binding.validate()?;
                Ok(Some(binding))
            }
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Immutable once recorded. A new enrollment uses a new local profile/key.
    pub(crate) fn record_binding(&self, id: Uuid, binding: &ServerBinding) -> Result<()> {
        self.load(id)?;
        binding.validate()?;
        if let Some(existing) = self.binding(id)? {
            return if &existing == binding {
                Ok(())
            } else {
                Err(Error::Conflict)
            };
        }
        let dir = self.profile_dir(id);
        write_new(
            &dir.join("server-binding.json"),
            &serde_json::to_vec(binding).map_err(|_| Error::Invalid)?,
        )?;
        platform::sync_dir(&dir)?;
        Ok(())
    }
}

impl Store {
    pub fn enabled(&self, id: Uuid) -> Result<bool> {
        self.load(id)?;
        match read_private(&self.profile_dir(id).join("enabled"), 1) {
            Ok(v) if v == b"1" => Ok(true),
            Ok(_) => Err(Error::Invalid),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
    pub fn set_enabled(&self, id: Uuid, enabled: bool) -> Result<()> {
        self.load(id)?;
        if enabled && (self.binding(id)?.is_none() || self.enrollment_pending(id)?) {
            return Err(Error::Authentication);
        }
        if self.enabled(id)? == enabled {
            return Ok(());
        }
        let dir = self.profile_dir(id);
        if enabled {
            write_new(&dir.join("enabled"), b"1")?
        } else {
            fs::remove_file(dir.join("enabled"))?
        }
        platform::sync_dir(&dir)?;
        Ok(())
    }
    /// An explicitly trusted local CA, not a certificate obtained from the remote server.
    pub fn set_trust_anchor(&self, id: Uuid, der: &[u8]) -> Result<()> {
        self.load(id)?;
        if self.binding(id)?.is_some() || der.is_empty() || der.len() > 32768 {
            return Err(Error::Invalid);
        }
        let mut roots = tokio_rustls::rustls::RootCertStore::empty();
        roots
            .add(tokio_rustls::rustls::pki_types::CertificateDer::from(der.to_vec()))
            .map_err(|_| Error::Invalid)?;
        let dir = self.profile_dir(id);
        write_new(&dir.join("trust.der"), der)?;
        platform::sync_dir(&dir)?;
        Ok(())
    }
    pub fn trust_anchor(&self, id: Uuid) -> Result<Option<Vec<u8>>> {
        self.load(id)?;
        match read_private(&self.profile_dir(id).join("trust.der"), 32768) {
            Ok(v) => Ok(Some(v)),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Same open file description: the native child keeps the flock until
    /// process exit even if its owning supervisor process dies.
    #[cfg(target_os = "linux")]
    pub(crate) fn worker_lock_fd(&self) -> std::os::fd::RawFd {
        use std::os::fd::AsRawFd;
        self._lock.as_raw_fd()
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
}
