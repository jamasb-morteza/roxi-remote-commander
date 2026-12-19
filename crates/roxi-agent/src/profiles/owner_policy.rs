//! Local owner execution policy persisted under `<profile_dir>/owner-policy.json` (mode 0600).
//! Fail-closed by default: every capability flag is false and no workspace root is mapped.
use super::{Store, store::read_private};
use crate::{Error, Result, platform};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const POLICY_FILE: &str = "owner-policy.json";
const MAX_POLICY_BYTES: usize = 65_536;
const MAX_WORKSPACES: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRoot {
    pub project_id: Uuid,
    pub workspace_id: Uuid,
    pub binding_id: Uuid,
    pub local_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
}

impl WorkspaceRoot {
    pub fn validate(&self) -> Result<()> {
        if self.project_id.is_nil() || self.workspace_id.is_nil() || self.binding_id.is_nil() {
            return Err(Error::Invalid);
        }
        if self.local_root.is_empty()
            || self.local_root.len() > 4096
            || self.local_root.chars().any(char::is_control)
            || !Path::new(&self.local_root).is_absolute()
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OwnerPolicy {
    #[serde(default)]
    pub auto_approve_read: bool,
    #[serde(default)]
    pub auto_approve_write: bool,
    #[serde(default)]
    pub auto_approve_process: bool,
    #[serde(default)]
    pub allow_owner_shell: bool,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceRoot>,
}

impl OwnerPolicy {
    pub fn validate(&self) -> Result<()> {
        if self.workspaces.len() > MAX_WORKSPACES {
            return Err(Error::Capacity);
        }
        let mut seen = BTreeSet::new();
        for ws in &self.workspaces {
            ws.validate()?;
            if !seen.insert(ws.binding_id) {
                return Err(Error::Conflict);
            }
        }
        Ok(())
    }

    pub fn any_enabled(&self) -> bool {
        (self.auto_approve_read || self.auto_approve_write || self.auto_approve_process) && !self.workspaces.is_empty()
    }

    pub fn resolve_root(&self, project_id: Uuid, workspace_id: Uuid, binding_id: Uuid) -> Option<PathBuf> {
        self.workspaces
            .iter()
            .find(|w| w.project_id == project_id && w.workspace_id == workspace_id && w.binding_id == binding_id)
            .map(|w| PathBuf::from(&w.local_root))
    }
}

fn write_replace_private(path: &Path, bytes: &[u8]) -> Result<()> {
    platform::write_replace_private(path, bytes)
}

impl Store {
    pub fn owner_policy(&self, id: Uuid) -> Result<OwnerPolicy> {
        self.load(id)?;
        let path = self.profile_dir(id).join(POLICY_FILE);
        match read_private(&path, MAX_POLICY_BYTES) {
            Ok(bytes) => {
                let policy: OwnerPolicy = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
                policy.validate()?;
                Ok(policy)
            }
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(OwnerPolicy::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save_owner_policy(&self, id: Uuid, policy: &OwnerPolicy) -> Result<()> {
        self.load(id)?;
        policy.validate()?;
        let bytes = serde_json::to_vec_pretty(policy).map_err(|_| Error::Invalid)?;
        if bytes.len() > MAX_POLICY_BYTES {
            return Err(Error::Capacity);
        }
        write_replace_private(&self.profile_dir(id).join(POLICY_FILE), &bytes)
    }

    pub fn set_owner_policy_flags(
        &self,
        id: Uuid,
        auto_approve_read: bool,
        auto_approve_write: bool,
        auto_approve_process: bool,
        allow_owner_shell: bool,
    ) -> Result<OwnerPolicy> {
        let mut policy = self.owner_policy(id)?;
        policy.auto_approve_read = auto_approve_read;
        policy.auto_approve_write = auto_approve_write;
        policy.auto_approve_process = auto_approve_process;
        policy.allow_owner_shell = allow_owner_shell;
        self.save_owner_policy(id, &policy)?;
        Ok(policy)
    }

    pub fn set_owner_workspace_root(
        &self,
        id: Uuid,
        project_id: Uuid,
        workspace_id: Uuid,
        binding_id: Uuid,
        local_root: &Path,
    ) -> Result<OwnerPolicy> {
        self.set_owner_workspace_root_with_meta(id, project_id, workspace_id, binding_id, local_root, None, None, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_owner_workspace_root_with_meta(
        &self,
        id: Uuid,
        project_id: Uuid,
        workspace_id: Uuid,
        binding_id: Uuid,
        local_root: &Path,
        organization_name: Option<String>,
        project_name: Option<String>,
        workspace_name: Option<String>,
    ) -> Result<OwnerPolicy> {
        if !local_root.is_absolute() {
            return Err(Error::Invalid);
        }
        let canonical = fs::canonicalize(local_root)?;
        if !fs::symlink_metadata(&canonical)?.is_dir() {
            return Err(Error::Invalid);
        }
        let local_root = canonical.to_str().ok_or(Error::Invalid)?.to_owned();
        let clean = |s: Option<String>| {
            s.map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty() && v.len() <= 200 && !v.chars().any(char::is_control))
        };
        let mut policy = self.owner_policy(id)?;
        policy.workspaces.retain(|w| w.binding_id != binding_id);
        policy.workspaces.push(WorkspaceRoot {
            project_id,
            workspace_id,
            binding_id,
            local_root,
            organization_name: clean(organization_name),
            project_name: clean(project_name),
            workspace_name: clean(workspace_name),
        });
        self.save_owner_policy(id, &policy)?;
        Ok(policy)
    }

    pub fn remove_owner_workspace_root(&self, id: Uuid, binding_id: Uuid) -> Result<OwnerPolicy> {
        let mut policy = self.owner_policy(id)?;
        let before = policy.workspaces.len();
        policy.workspaces.retain(|w| w.binding_id != binding_id);
        if policy.workspaces.len() == before {
            return Err(Error::Invalid);
        }
        self.save_owner_policy(id, &policy)?;
        Ok(policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_policy_defaults_fail_closed_and_persists_privately() {
        let dir = tempfile::tempdir().unwrap();
        let ws_dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("store")).unwrap();
        let profile = store.create("https://commander.example.invalid", "laptop").unwrap();

        let default_policy = store.owner_policy(profile.id).unwrap();
        assert_eq!(default_policy, OwnerPolicy::default());
        assert!(!default_policy.any_enabled());

        let project_id = Uuid::new_v4();
        let workspace_id = Uuid::new_v4();
        let binding_id = Uuid::new_v4();
        store
            .set_owner_workspace_root(profile.id, project_id, workspace_id, binding_id, ws_dir.path())
            .unwrap();
        let updated = store
            .set_owner_policy_flags(profile.id, true, true, true, true)
            .unwrap();
        assert!(updated.any_enabled());
        assert_eq!(
            updated.resolve_root(project_id, workspace_id, binding_id),
            Some(fs::canonicalize(ws_dir.path()).unwrap())
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let policy_path = store.profile_dir(profile.id).join(POLICY_FILE);
            let mode = fs::symlink_metadata(&policy_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let removed = store.remove_owner_workspace_root(profile.id, binding_id).unwrap();
        assert!(removed.workspaces.is_empty());
        assert!(!removed.any_enabled());
    }
}
