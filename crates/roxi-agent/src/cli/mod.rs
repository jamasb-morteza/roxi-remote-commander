//! Friendly, interactive, graphical CLI for `roxicommander` (and `roxi-agent` short commands).
//! Designed so non-technical users can connect a computer, allow folders without UUIDs,
//! and manage the background worker with simple Enter defaults.
pub mod ui;

use crate::{
    Error, Result,
    connections::{managed_ops::DeviceBinding, supervisor::State},
    daemon::control::{self, ProfileDetail, Request},
    profiles::{OwnerPolicy, Store, enrollment::Step},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const DEFAULT_SERVER_URL: &str = "https://commander.roxivia.ir";
const UNIT_NAME: &str = "roxi-agent.service";

pub fn default_state_dir() -> Result<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return Ok(PathBuf::from(local).join("roxi-agent"));
        }
        let profile = std::env::var("USERPROFILE").map_err(|_| Error::Invalid)?;
        return Ok(PathBuf::from(profile).join("AppData").join("Local").join("roxi-agent"));
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_STATE_HOME")
            && !xdg.is_empty()
            && xdg.starts_with('/')
        {
            return Ok(PathBuf::from(xdg).join("roxi-agent"));
        }
        let home = std::env::var("HOME").map_err(|_| Error::Invalid)?;
        if !home.starts_with('/') {
            return Err(Error::Invalid);
        }
        Ok(PathBuf::from(home).join(".local/state/roxi-agent"))
    }
}

fn default_hostname() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Ok(name) = std::env::var("COMPUTERNAME") {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        "my-computer".to_string()
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(s) = fs::read_to_string("/etc/hostname") {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        let mut buf = [0u8; 128];
        let rc = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
        if rc == 0 {
            let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
            if let Ok(name) = std::str::from_utf8(&buf[..end]) {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
        "my-computer".to_string()
    }
}

fn ensure_state_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// Live-aware helpers: transparently talk to running daemon over `control.sock`,
/// or open `Store` directly when daemon is stopped. Never causes `conflicting state`.
pub async fn load_profiles(dir: &Path) -> Result<Vec<ProfileDetail>> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    if let Ok(reply) = control::request(dir, &Request::ProfileDetails).await
        && reply.ok
        && let Some(data) = reply.data
        && let Ok(list) = serde_json::from_value::<Vec<ProfileDetail>>(data)
    {
        return Ok(list);
    }
    let store = Store::open(dir)?;
    let mut out = Vec::new();
    for id in store.profile_ids()? {
        if let Ok(p) = store.load(id) {
            out.push(ProfileDetail {
                id,
                label: p.label,
                origin: p.origin,
                enabled: store.enabled(id).unwrap_or(false),
                state: None,
                cert_not_after: store.tls_expiry(id).ok().flatten().map(|e| e.not_after),
                policy: store.owner_policy(id).unwrap_or_default(),
                device_id: store.binding(id).ok().flatten().map(|b| b.device_id),
                organization_id: store.managed_config(id).ok().flatten().map(|c| c.organization_id),
            });
        }
    }
    Ok(out)
}

pub async fn policy_show_live(dir: &Path, id: Uuid) -> Result<OwnerPolicy> {
    match Store::open(dir) {
        Ok(s) => s.owner_policy(id),
        Err(Error::Conflict) => {
            let r = control::request(dir, &Request::OwnerPolicyShow { profile_id: id }).await?;
            if !r.ok {
                return Err(Error::Conflict);
            }
            serde_json::from_value(r.data.ok_or(Error::Invalid)?).map_err(|_| Error::Invalid)
        }
        Err(e) => Err(e),
    }
}

pub async fn policy_set_flags_live(
    dir: &Path,
    id: Uuid,
    read: bool,
    write: bool,
    process: bool,
    shell: bool,
) -> Result<OwnerPolicy> {
    match Store::open(dir) {
        Ok(s) => s.set_owner_policy_flags(id, read, write, process, shell),
        Err(Error::Conflict) => {
            let r = control::request(
                dir,
                &Request::OwnerPolicySetFlags {
                    profile_id: id,
                    read,
                    write,
                    process,
                    shell,
                },
            )
            .await?;
            if !r.ok {
                return Err(Error::Conflict);
            }
            serde_json::from_value(r.data.ok_or(Error::Invalid)?).map_err(|_| Error::Invalid)
        }
        Err(e) => Err(e),
    }
}

pub async fn policy_set_root_live(
    dir: &Path,
    id: Uuid,
    project_id: Uuid,
    workspace_id: Uuid,
    binding_id: Uuid,
    local_root: &Path,
) -> Result<OwnerPolicy> {
    policy_set_root_with_meta_live(
        dir,
        id,
        project_id,
        workspace_id,
        binding_id,
        local_root,
        None,
        None,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn policy_set_root_with_meta_live(
    dir: &Path,
    id: Uuid,
    project_id: Uuid,
    workspace_id: Uuid,
    binding_id: Uuid,
    local_root: &Path,
    organization_name: Option<String>,
    project_name: Option<String>,
    workspace_name: Option<String>,
) -> Result<OwnerPolicy> {
    match Store::open(dir) {
        Ok(s) => s.set_owner_workspace_root_with_meta(
            id,
            project_id,
            workspace_id,
            binding_id,
            local_root,
            organization_name,
            project_name,
            workspace_name,
        ),
        Err(Error::Conflict) => {
            let local_str = local_root.to_str().ok_or(Error::Invalid)?.to_string();
            let r = control::request(
                dir,
                &Request::OwnerPolicySetRoot {
                    profile_id: id,
                    project_id,
                    workspace_id,
                    binding_id,
                    local_root: local_str,
                    organization_name,
                    project_name,
                    workspace_name,
                },
            )
            .await?;
            if !r.ok {
                return Err(Error::Conflict);
            }
            serde_json::from_value(r.data.ok_or(Error::Invalid)?).map_err(|_| Error::Invalid)
        }
        Err(e) => Err(e),
    }
}

pub async fn policy_remove_root_live(dir: &Path, id: Uuid, binding_id: Uuid) -> Result<OwnerPolicy> {
    match Store::open(dir) {
        Ok(s) => s.remove_owner_workspace_root(id, binding_id),
        Err(Error::Conflict) => {
            let r = control::request(
                dir,
                &Request::OwnerPolicyRemoveRoot {
                    profile_id: id,
                    binding_id,
                },
            )
            .await?;
            if !r.ok {
                return Err(Error::Conflict);
            }
            serde_json::from_value(r.data.ok_or(Error::Invalid)?).map_err(|_| Error::Invalid)
        }
        Err(e) => Err(e),
    }
}

async fn list_server_bindings_live(dir: &Path, id: Uuid) -> Result<Vec<DeviceBinding>> {
    let r = control::request(dir, &Request::ListServerBindings { profile_id: id }).await?;
    if !r.ok {
        return Err(Error::Transport);
    }
    serde_json::from_value(r.data.ok_or(Error::Invalid)?).map_err(|_| Error::Invalid)
}

fn systemd_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        Command::new("systemctl")
            .args(["--user", "show-environment"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn service_is_active() -> bool {
    #[cfg(target_os = "linux")]
    {
        Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", UNIT_NAME])
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn daemon_is_reachable(dir: &Path) -> bool {
    control::is_reachable(dir)
}

#[cfg(not(target_os = "linux"))]
fn ensure_personal_systemd_unit(_dir: &Path) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn ensure_personal_systemd_unit(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let home = std::env::var("HOME").map_err(|_| Error::Invalid)?;
    let config_home = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| s.starts_with('/'))
        .unwrap_or_else(|| format!("{home}/.config"));
    let unit_dir = PathBuf::from(&config_home).join("systemd/user");
    let dropin_dir = unit_dir.join(format!("{UNIT_NAME}.d"));
    fs::create_dir_all(&dropin_dir)?;

    let preferred_bin = PathBuf::from(&home).join(".local/bin/roxi-agent");
    let exe = if preferred_bin.exists() {
        preferred_bin
    } else {
        std::env::current_exe()?
    };
    let exe_str = exe.to_str().ok_or(Error::Invalid)?;
    let dir_str = dir.to_str().ok_or(Error::Invalid)?;

    let unit_path = unit_dir.join(UNIT_NAME);
    if !unit_path.exists() {
        let unit = format!(
            "[Unit]\n\
             Description=Roxi Commander Agent (background worker)\n\
             After=network-online.target\n\n\
             [Service]\n\
             Type=simple\n\
             StateDirectory=roxi-agent\n\
             StateDirectoryMode=0700\n\
             ExecStart={exe_str} daemon-personal {dir_str}\n\
             UMask=0077\n\
             NoNewPrivileges=true\n\
             CPUWeight=50\n\
             MemoryHigh=1G\n\
             MemoryMax=2G\n\
             TasksMax=256\n\
             Restart=on-failure\n\
             RestartSec=5s\n\
             TimeoutStopSec=15s\n\n\
             [Install]\n\
             WantedBy=default.target\n"
        );
        fs::write(&unit_path, unit)?;
        fs::set_permissions(&unit_path, fs::Permissions::from_mode(0o644))?;
    }

    let dropin_path = dropin_dir.join("personal-mvp.conf");
    let dropin = format!(
        "[Service]\n\
         ExecStart=\n\
         ExecStart={exe_str} daemon-personal {dir_str}\n\
         MemoryHigh=1G\n\
         MemoryMax=2G\n\
         TasksMax=256\n"
    );
    fs::write(&dropin_path, dropin)?;
    fs::set_permissions(&dropin_path, fs::Permissions::from_mode(0o644))?;

    let _ = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if let Ok(user) = std::env::var("USER") {
        let _ = Command::new("loginctl")
            .args(["enable-linger", &user])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    Ok(())
}

async fn wait_until_online(dir: &Path, profile_id: Uuid, max_secs: u64) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(max_secs);
    while tokio::time::Instant::now() < deadline {
        if let Ok(r) = control::request(dir, &Request::Status).await
            && r.ok
            && r.profiles
                .iter()
                .any(|p| p.id == profile_id && p.state == Some(State::Online))
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
    }
    false
}

fn try_open_browser(url: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }
    #[cfg(not(target_os = "windows"))]
    {
        let has_display = std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
        if !has_display {
            return false;
        }
        Command::new("xdg-open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }
}

fn profile_org_tag(p: &ProfileDetail) -> String {
    let known_org_name = p
        .policy
        .workspaces
        .iter()
        .find_map(|w| w.organization_name.as_deref())
        .filter(|s| !s.is_empty());
    match (known_org_name, p.organization_id) {
        (Some(name), Some(org_id)) => format!("org {name} ({})", &org_id.to_string()[..8]),
        (Some(name), None) => format!("org {name}"),
        (None, Some(org_id)) => format!("org {}", &org_id.to_string()[..8]),
        (None, None) => format!("profile {}", &p.id.to_string()[..8]),
    }
}

fn binding_org_display(b: &DeviceBinding, fallback_org_id: Option<Uuid>) -> String {
    let id = b.organization_id.or(fallback_org_id);
    match (b.organization_name.as_deref().filter(|s| !s.is_empty()), id) {
        (Some(name), Some(oid)) => format!("{name} ({})", &oid.to_string()[..8]),
        (Some(name), None) => name.to_string(),
        (None, Some(oid)) => oid.to_string(),
        (None, None) => "Unknown organization".to_string(),
    }
}

fn pick_profile<'a>(profiles: &'a [ProfileDetail], prompt: &str) -> Result<Option<&'a ProfileDetail>> {
    if profiles.is_empty() {
        return Ok(None);
    }
    if profiles.len() == 1 {
        return Ok(Some(&profiles[0]));
    }
    let labels: Vec<(String, String)> = profiles
        .iter()
        .map(|p| {
            let status = match p.state {
                Some(State::Online) => "online",
                Some(State::Connecting) => "connecting",
                _ if p.enabled => "enabled",
                _ => "paused",
            };
            let org_tag = profile_org_tag(p);
            let folders = p.policy.workspaces.len();
            (
                format!("{}  [{}]", p.label, org_tag),
                format!("{} · {} · {} folder(s)", p.origin, status, folders),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = labels.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let Some(idx) = ui::select(prompt, &refs, 0)? else {
        return Ok(None);
    };
    Ok(Some(&profiles[idx]))
}

fn format_expiry(not_after: Option<i64>) -> String {
    let Some(ts) = not_after else {
        return ui::dim("No certificate yet");
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let diff = ts - now;
    if diff <= 0 {
        return ui::bold_red("Expired");
    }
    let days = diff / 86_400;
    let hours = (diff % 86_400) / 3_600;
    if days > 0 {
        ui::green(&format!("Valid ({days}d {hours}h left · auto-renews)"))
    } else {
        ui::yellow(&format!("Renewing soon ({hours}h left)"))
    }
}

fn format_permissions(policy: &OwnerPolicy) -> String {
    let mut parts = Vec::new();
    if policy.auto_approve_read {
        parts.push(ui::pill_cyan("READ"));
    }
    if policy.auto_approve_write {
        parts.push(ui::pill_green("EDIT"));
    }
    if policy.auto_approve_process && policy.allow_owner_shell {
        parts.push(ui::pill_yellow("SHELL"));
    }
    if parts.is_empty() {
        ui::pill_dim("NONE")
    } else {
        parts.join(" ")
    }
}

/// Entry point for short, human-friendly commands (`roxicommander` or `roxi-agent <short-cmd>`).
/// Returns `Ok(true)` if the command was handled, `Ok(false)` to fall through to legacy CLI.
pub async fn try_dispatch(args: &[String]) -> Result<bool> {
    let mut dir_override: Option<PathBuf> = None;
    let mut rest: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--dir" && i + 1 < args.len() {
            dir_override = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else {
            rest.push(args[i].as_str());
            i += 1;
        }
    }

    let cmd = rest.first().copied();
    let is_short = matches!(
        cmd,
        None | Some(
            "menu"
                | "setup"
                | "allow"
                | "disallow"
                | "status"
                | "start"
                | "stop"
                | "restart"
                | "logs"
                | "run"
                | "help"
                | "-h"
                | "--help"
        )
    );
    if !is_short {
        return Ok(false);
    }

    let dir = match dir_override {
        Some(d) => d,
        None => default_state_dir()?,
    };

    match cmd {
        None | Some("menu") => cmd_menu(&dir).await?,
        Some("setup") => cmd_setup(&dir, rest.get(1).copied()).await?,
        Some("allow") => cmd_allow(&dir).await?,
        Some("disallow") => cmd_disallow(&dir).await?,
        Some("status") => cmd_status(&dir).await?,
        Some("start") => cmd_start(&dir).await?,
        Some("stop") => cmd_stop().await?,
        Some("restart") => cmd_restart(&dir).await?,
        Some("logs") => cmd_logs()?,
        Some("run") => cmd_run(&dir).await?,
        Some("help" | "-h" | "--help") => cmd_help(),
        _ => return Ok(false),
    }
    Ok(true)
}

async fn cmd_menu(dir: &Path) -> Result<()> {
    ui::banner("Personal remote worker · easy interactive mode");
    let profiles = load_profiles(dir).await.unwrap_or_default();
    let running = service_is_active() || daemon_is_reachable(dir);
    let online_count = profiles.iter().filter(|p| p.state == Some(State::Online)).count();
    let folders_count: usize = profiles.iter().map(|p| p.policy.workspaces.len()).sum();

    let status_dot = if running && online_count > 0 {
        ui::bold_green("● Online")
    } else if running {
        ui::bold_yellow("◐ Worker running (connecting)")
    } else {
        ui::dim("○ Worker stopped")
    };
    println!(
        "  Status: {}   {} {}   {} {}\n",
        status_dot,
        ui::dim("Profiles:"),
        ui::bold(&profiles.len().to_string()),
        ui::dim("Allowed folders:"),
        ui::bold(&folders_count.to_string()),
    );

    let default_idx = if profiles.is_empty() {
        0
    } else if folders_count == 0 {
        1
    } else {
        2
    };

    let worker_label = if running { "Restart worker" } else { "Start worker" };
    let worker_desc = if running {
        "Reload background service cleanly"
    } else {
        "Start background worker service"
    };

    let items = [
        ("Setup computer", "Connect this computer & start worker"),
        ("Allow folder", "Approve folders added in the web panel (no UUIDs)"),
        ("Status", "Show connection, permissions & allowed folders"),
        (worker_label, worker_desc),
        ("Stop worker", "Pause background worker"),
        ("Remove folder", "Revoke local access to an allowed folder"),
        ("Live logs", "Stream worker activity in real time"),
        ("Exit", ""),
    ];

    let Some(choice) = ui::select("What would you like to do?", &items, default_idx)? else {
        return Ok(());
    };
    println!();
    match choice {
        0 => cmd_setup(dir, None).await?,
        1 => cmd_allow(dir).await?,
        2 => cmd_status(dir).await?,
        3 => {
            if running {
                cmd_restart(dir).await?
            } else {
                cmd_start(dir).await?
            }
        }
        4 => cmd_stop().await?,
        5 => cmd_disallow(dir).await?,
        6 => cmd_logs()?,
        _ => {}
    }
    Ok(())
}

async fn cmd_setup(dir: &Path, url_arg: Option<&str>) -> Result<()> {
    ui::banner("Connect this computer in 3 quick steps");
    println!(
        "  {}\n",
        ui::dim("Tip: just press Enter to accept the default in [brackets].")
    );
    ensure_state_dir(dir)?;

    ui::step(1, 3, "Server & computer name");
    let origin = match url_arg {
        Some(u) => {
            ui::info(&format!("Server: {}", ui::bold(u)));
            u.trim_end_matches('/').to_string()
        }
        None => ui::prompt_text("Server URL", DEFAULT_SERVER_URL)?
            .trim_end_matches('/')
            .to_string(),
    };
    let host_default = default_hostname();
    let label = ui::prompt_text("Computer name", &host_default)?;

    ui::step(2, 3, "Choose what your AI assistant can do on this computer");
    let modes = [
        (
            "Personal (Recommended)",
            "Read files, edit code, and run terminal commands in allowed folders",
        ),
        ("Read-only (Safe)", "Only view and search files inside allowed folders"),
    ];
    let Some(mode_idx) = ui::select("Access mode", &modes, 0)? else {
        ui::warn("Setup cancelled.");
        return Ok(());
    };
    let personal_full = mode_idx == 0;

    ui::step(3, 3, "Approve this computer in your browser");
    let spinner = ui::Spinner::start("Contacting server to start pairing…");
    let id = match crate::daemon::enrollment::create(dir, &origin, &label).await {
        Ok(id) => {
            spinner.clear().await;
            id
        }
        Err(e) => {
            spinner
                .finish_err(&format!("Could not initialize pairing ({e}). Check the server URL."))
                .await;
            return Err(e);
        }
    };

    let mut shown = false;
    let mut wait_spinner: Option<ui::Spinner> = None;
    let enroll_work = async {
        loop {
            let delay = match crate::daemon::enrollment::local_step(dir, id, false).await? {
                Step::Running => 1,
                Step::Progress => {
                    if let Some(sp) = wait_spinner.take() {
                        sp.finish_ok("Approved in browser! Installing mTLS certificate…").await;
                    }
                    wait_spinner = Some(ui::Spinner::start("Completing secure mTLS certificate setup…"));
                    1
                }
                Step::Retryable => 4,
                Step::AwaitingApproval {
                    authorization_url,
                    fingerprint,
                    ..
                } => {
                    if !shown {
                        if let Some(sp) = wait_spinner.take() {
                            sp.clear().await;
                        }
                        let short_code = if fingerprint.len() >= 12 {
                            format!("{} … {}", &fingerprint[..6], &fingerprint[fingerprint.len() - 6..])
                        } else {
                            fingerprint.clone()
                        };
                        let opened = try_open_browser(&authorization_url);
                        let mut lines = vec![
                            format!("Security code:  {}", ui::bold_cyan(&short_code)),
                            format!(
                                "Browser:        {}",
                                if opened {
                                    ui::green("Opened automatically")
                                } else {
                                    ui::yellow("Open the link below in your browser")
                                }
                            ),
                            String::new(),
                            ui::cyan(&authorization_url),
                        ];
                        if !opened {
                            lines.push(String::new());
                            lines.push(ui::dim(
                                "Sign in on the web panel, confirm the code, and click Approve.",
                            ));
                        }
                        println!();
                        ui::card("Approve in Browser", &lines);
                        println!();
                        wait_spinner = Some(ui::Spinner::start("Waiting for your approval in the browser…"));
                        shown = true;
                    }
                    3
                }
                Step::NeedsCertificateApproval {
                    authorization_url,
                    fingerprint,
                    ..
                } => {
                    if let Some(sp) = wait_spinner.take() {
                        sp.clear().await;
                    }
                    ui::warn("Approval expired before certificate was issued. Re-open this link:");
                    println!(
                        "  {}\n  Fingerprint: {}",
                        ui::cyan(&authorization_url),
                        ui::dim(&fingerprint)
                    );
                    return Err(Error::Authentication);
                }
                Step::Complete { .. } => {
                    if let Some(sp) = wait_spinner.take() {
                        sp.finish_ok("Computer approved & mTLS certificate installed!").await;
                    } else {
                        ui::ok("Computer approved & mTLS certificate installed!");
                    }
                    return Ok(());
                }
                Step::Cancelled => {
                    if let Some(sp) = wait_spinner.take() {
                        sp.finish_warn("Setup cancelled.").await;
                    }
                    return Err(Error::Conflict);
                }
            };
            tokio::time::sleep(Duration::from_secs(delay)).await;
        }
    };

    let enroll_res = tokio::select! {
        val = tokio::time::timeout(Duration::from_secs(540), enroll_work) => val.unwrap_or(Err(Error::Transport)),
        _ = tokio::signal::ctrl_c() => Err(Error::Transport),
    };
    if let Err(e) = enroll_res {
        ui::err(&format!("Setup did not complete ({e})."));
        ui::info(&format!(
            "You can resume anytime with: roxi-agent connect-resume {} {id}",
            dir.display()
        ));
        return Err(e);
    }

    // Apply owner policy flags live (no restart needed).
    policy_set_flags_live(dir, id, true, personal_full, personal_full, personal_full).await?;
    ui::ok(if personal_full {
        "Personal permissions saved (Read, Edit & Shell)"
    } else {
        "Read-only permissions saved"
    });

    // Ensure background worker is installed & running, and connect this profile.
    if systemd_available() {
        ensure_personal_systemd_unit(dir)?;
        if !service_is_active() {
            let sp = ui::Spinner::start("Starting background worker service…");
            let status = Command::new("systemctl")
                .args(["--user", "enable", "--now", UNIT_NAME])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if status.is_ok_and(|s| s.success()) {
                // Wait briefly for control.sock
                for _ in 0..15 {
                    if daemon_is_reachable(dir) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                sp.finish_ok("Background worker service enabled & running").await;
            } else {
                sp.finish_warn("Could not start systemd user service automatically. Run: roxicommander run")
                    .await;
            }
        }
        let _ = control::request(dir, &Request::Connect { profile_id: id }).await;
        let sp = ui::Spinner::start("Connecting to server over mTLS…");
        if wait_until_online(dir, id, 12).await {
            sp.finish_ok(&format!("Connected! \"{label}\" is now Online")).await;
        } else {
            sp.finish_warn("Worker started — still connecting in the background. Check with: roxicommander status")
                .await;
        }
    } else {
        // Enable profile directly if no systemd user session
        if let Ok(s) = Store::open(dir) {
            let _ = s.set_enabled(id, true);
        }
        ui::warn("systemd user session not detected; start the worker manually with: roxicommander run");
    }

    println!();
    ui::card(
        "All set! Next step",
        &[
            format!("1. Open {} and add a folder to a project.", ui::cyan(&origin)),
            format!("2. Come back here and run:  {}", ui::bold_green("roxicommander allow")),
            String::new(),
            ui::dim("Check status anytime with: roxicommander status"),
        ],
    );
    println!();
    Ok(())
}

async fn cmd_allow(dir: &Path) -> Result<()> {
    ui::banner("Allow folders on this computer");
    let mut profiles = load_profiles(dir).await?;
    if profiles.is_empty() {
        ui::warn("This computer is not connected yet.");
        if ui::prompt_confirm("Run setup now?", true)? {
            return cmd_setup(dir, None).await;
        }
        return Ok(());
    }

    // Make sure background worker is running & online so we can fetch bindings directly from server.
    if !daemon_is_reachable(dir) {
        ui::warn("Background worker is currently stopped.");
        if systemd_available() && ui::prompt_confirm("Start the worker now?", true)? {
            cmd_start(dir).await?;
            profiles = load_profiles(dir).await?;
        } else {
            ui::info(
                "Start the worker with `roxicommander start` (or `roxicommander run`), then run `roxicommander allow` again.",
            );
            return Ok(());
        }
    }

    // Scan all enabled profiles so folders across multiple organizations are never hidden behind identical host labels.
    let target_profiles: Vec<ProfileDetail> = {
        let enabled: Vec<ProfileDetail> = profiles.iter().filter(|p| p.enabled).cloned().collect();
        if enabled.is_empty() {
            match pick_profile(&profiles, "Select computer profile")? {
                Some(p) => vec![p.clone()],
                None => return Ok(()),
            }
        } else {
            enabled
        }
    };

    let sp = ui::Spinner::start(&format!(
        "Fetching folders across {} connected profile(s)…",
        target_profiles.len()
    ));

    let mut new_items: Vec<(ProfileDetail, DeviceBinding)> = Vec::new();
    let mut existing_items: Vec<(ProfileDetail, DeviceBinding)> = Vec::new();
    let mut fetch_errors = 0usize;

    for mut profile in target_profiles {
        if profile.state != Some(State::Online) && !wait_until_online(dir, profile.id, 8).await {
            fetch_errors += 1;
            continue;
        }
        profile.state = Some(State::Online);
        match list_server_bindings_live(dir, profile.id).await {
            Ok(bindings) => {
                let policy = policy_show_live(dir, profile.id).await.unwrap_or_default();
                for b in bindings {
                    if policy.workspaces.iter().any(|w| w.binding_id == b.binding_id) {
                        existing_items.push((profile.clone(), b));
                    } else {
                        new_items.push((profile.clone(), b));
                    }
                }
            }
            Err(_) => {
                fetch_errors += 1;
            }
        }
    }
    sp.clear().await;

    if fetch_errors > 0 && new_items.is_empty() && existing_items.is_empty() {
        ui::err("Could not fetch folder list from server. Make sure the server & worker are online.");
        return Err(Error::Transport);
    }

    if !existing_items.is_empty() {
        ui::info(&format!(
            "{} folder(s) already allowed on this computer:",
            existing_items.len()
        ));
        for (p, b) in &existing_items {
            let org_disp = binding_org_display(b, p.organization_id);
            println!(
                "     {} [{}] {} / {}",
                ui::green("✓"),
                ui::cyan(&org_disp),
                ui::bold(&b.project_name),
                b.workspace_name,
            );
            println!("       {}", ui::dim(&b.requested_root));
        }
        println!();
    }

    if new_items.is_empty() {
        let origin = profiles
            .first()
            .map(|p| p.origin.as_str())
            .unwrap_or(DEFAULT_SERVER_URL);
        ui::card(
            "Nothing waiting for local approval",
            &[
                "Every folder assigned to this computer is already allowed locally.".to_string(),
                String::new(),
                format!(
                    "To add a new one, open {} → Organization → Project → {}",
                    ui::cyan(origin),
                    ui::bold("+ Add folder")
                ),
                format!(
                    "If the web panel shows {}, click {} on that folder card.",
                    ui::yellow("Web access not granted"),
                    ui::bold("Grant access")
                ),
            ],
        );
        println!();
        return Ok(());
    }

    let to_approve: Vec<(ProfileDetail, DeviceBinding)> = if new_items.len() == 1 {
        let (p, b) = &new_items[0];
        let org_disp = binding_org_display(b, p.organization_id);
        ui::card(
            "New folder waiting for local approval",
            &[
                format!("Organization: {}", ui::bold(&org_disp)),
                format!("Project:      {}", ui::bold(&b.project_name)),
                format!("Folder:       {}", b.workspace_name),
                format!("Path:         {}", ui::cyan(&b.requested_root)),
                format!("Computer:     {} ({})", p.label, ui::dim(&p.id.to_string()[..8])),
            ],
        );
        println!();
        if ui::prompt_confirm("Allow your AI assistant to access this folder?", true)? {
            new_items
        } else {
            ui::warn("Skipped.");
            return Ok(());
        }
    } else {
        let mut options: Vec<(String, String)> = vec![(
            format!("Allow all {} new folders (Recommended)", new_items.len()),
            "Approve every folder listed below".to_string(),
        )];
        for (p, b) in &new_items {
            let org_disp = binding_org_display(b, p.organization_id);
            options.push((
                format!("[{}] {} / {}", org_disp, b.project_name, b.workspace_name),
                b.requested_root.clone(),
            ));
        }
        let refs: Vec<(&str, &str)> = options.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let Some(choice) = ui::select("Found new folders waiting for approval", &refs, 0)? else {
            ui::warn("Cancelled.");
            return Ok(());
        };
        if choice == 0 {
            new_items
        } else {
            vec![new_items[choice - 1].clone()]
        }
    };

    println!();
    let mut approved_count = 0usize;
    for (profile, b) in to_approve {
        let path = Path::new(&b.requested_root);
        if !path.exists() {
            ui::warn(&format!("Path does not exist on disk yet: {}", b.requested_root));
            if ui::prompt_confirm("Create this folder now?", true)? {
                fs::create_dir_all(path)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
                }
                ui::ok("Created folder");
            } else {
                ui::warn("Skipped missing folder.");
                continue;
            }
        }
        #[cfg(unix)]
        if let Ok(meta) = fs::metadata(path) {
            use std::os::unix::fs::PermissionsExt;
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o022 != 0 {
                let fixed = mode & !0o022;
                ui::warn(&format!(
                    "Folder \"{}\" has group/world write permission ({:03o}). Roxi requires {:03o} for safe file editing.",
                    b.requested_root, mode, fixed
                ));
                if ui::prompt_confirm(&format!("Fix permission to {:03o} now?", fixed), true)? {
                    if let Err(e) = fs::set_permissions(path, fs::Permissions::from_mode(fixed)) {
                        ui::warn(&format!("Could not change permission automatically: {e}"));
                    } else {
                        ui::ok(&format!("Updated permission to {:03o}", fixed));
                    }
                }
            }
        }

        policy_set_root_with_meta_live(
            dir,
            profile.id,
            b.project_id,
            b.workspace_id,
            b.binding_id,
            path,
            b.organization_name.clone(),
            Some(b.project_name.clone()),
            Some(b.workspace_name.clone()),
        )
        .await?;
        let org_disp = binding_org_display(&b, profile.organization_id);
        ui::ok(&format!(
            "Allowed [{}] {} / {} ({})",
            ui::cyan(&org_disp),
            ui::bold(&b.project_name),
            b.workspace_name,
            ui::dim(&b.requested_root)
        ));
        approved_count += 1;
    }

    if approved_count > 0 {
        println!();
        ui::info("Active immediately — no worker restart needed!");
        println!();
    }
    Ok(())
}

async fn cmd_disallow(dir: &Path) -> Result<()> {
    ui::banner("Remove an allowed folder");
    let profiles = load_profiles(dir).await?;
    let Some(profile) = pick_profile(&profiles, "Select computer profile")? else {
        ui::warn("No profiles found.");
        return Ok(());
    };
    if profile.policy.workspaces.is_empty() {
        ui::info("No folders are currently allowed on this computer.");
        return Ok(());
    }
    let options: Vec<(String, String)> = profile
        .policy
        .workspaces
        .iter()
        .map(|w| {
            let label = match (&w.organization_name, &w.project_name, &w.workspace_name) {
                (Some(org), Some(proj), Some(ws)) => format!("[{org}] {proj} / {ws}"),
                (_, Some(proj), Some(ws)) => format!("{proj} / {ws}"),
                _ => w.local_root.clone(),
            };
            (
                label,
                format!("{} · binding {}", w.local_root, &w.binding_id.to_string()[..8]),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = options.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let Some(idx) = ui::select("Choose a folder to revoke locally", &refs, 0)? else {
        return Ok(());
    };
    let target = &profile.policy.workspaces[idx];
    if ui::prompt_confirm(&format!("Remove access to {}?", target.local_root), true)? {
        policy_remove_root_live(dir, profile.id, target.binding_id).await?;
        ui::ok(&format!("Removed {} (effective immediately)", target.local_root));
    }
    Ok(())
}

async fn cmd_status(dir: &Path) -> Result<()> {
    ui::banner("Computer & Worker Status");
    let running = service_is_active() || daemon_is_reachable(dir);
    let worker_line = if service_is_active() {
        format!(
            "{} {}",
            ui::bold_green("● Running"),
            ui::dim("(systemd · daemon-personal)")
        )
    } else if daemon_is_reachable(dir) {
        format!("{} {}", ui::bold_green("● Running"), ui::dim("(foreground)"))
    } else {
        format!(
            "{} {}",
            ui::bold_yellow("○ Stopped"),
            ui::dim("— run `roxicommander start`")
        )
    };

    let profiles = load_profiles(dir).await?;
    ui::card(
        "Background Worker",
        &[
            format!("Service:    {worker_line}"),
            format!("State dir:  {}", ui::dim(&dir.display().to_string())),
            format!("Profiles:   {}", ui::bold(&profiles.len().to_string())),
        ],
    );
    println!();

    if profiles.is_empty() {
        ui::info(&format!(
            "No computer connected yet. Run {} to get started.",
            ui::bold_green("roxicommander setup")
        ));
        println!();
        return Ok(());
    }

    for p in &profiles {
        let conn = match p.state {
            Some(State::Online) => ui::bold_green("● Online"),
            Some(State::Connecting) => ui::bold_yellow("◐ Connecting"),
            Some(State::Backoff) => ui::bold_yellow("◐ Reconnecting"),
            Some(State::AuthenticationRejected) => ui::bold_red("✕ Auth rejected"),
            Some(State::Stopped) | None if p.enabled && !running => ui::dim("○ Waiting for worker"),
            _ => ui::dim("○ Paused"),
        };

        let org_line = match (
            p.policy.workspaces.iter().find_map(|w| w.organization_name.as_deref()),
            p.organization_id,
        ) {
            (Some(name), Some(oid)) => format!("{} ({})", ui::bold(name), ui::dim(&oid.to_string())),
            (Some(name), None) => ui::bold(name),
            (None, Some(oid)) => ui::dim(&oid.to_string()),
            (None, None) => ui::dim("Not enrolled"),
        };

        let mut lines = vec![
            format!("Connection:   {conn}"),
            format!("Organization: {org_line}"),
            format!("Server:       {}", ui::cyan(&p.origin)),
            format!("Certificate:  {}", format_expiry(p.cert_not_after)),
            format!("Permissions:  {}", format_permissions(&p.policy)),
            format!("Profile ID:   {}", ui::dim(&p.id.to_string())),
        ];
        if let Some(dev_id) = p.device_id {
            lines.push(format!("Device ID:    {}", ui::dim(&dev_id.to_string())));
        }
        lines.push(String::new());
        if p.policy.workspaces.is_empty() {
            lines.push(format!(
                "Folders:      {}  {}",
                ui::yellow("None allowed yet"),
                ui::dim("(run `roxicommander allow`)")
            ));
        } else {
            lines.push(format!("Allowed folders ({}):", p.policy.workspaces.len()));
            for ws in &p.policy.workspaces {
                let note = match fs::metadata(&ws.local_root) {
                    Err(_) => ui::red("missing"),
                    #[cfg(unix)]
                    Ok(m)
                        if ({
                            use std::os::unix::fs::PermissionsExt;
                            (m.permissions().mode() & 0o022) != 0
                        }) =>
                    {
                        ui::yellow("group-writable")
                    }
                    Ok(_) => ui::green("ready"),
                };
                match (&ws.organization_name, &ws.project_name, &ws.workspace_name) {
                    (Some(org), Some(proj), Some(name)) => {
                        lines.push(format!(
                            "  • [{}] {} / {}  [{}]",
                            ui::cyan(org),
                            ui::bold(proj),
                            name,
                            note
                        ));
                        lines.push(format!("    {}", ui::dim(&ws.local_root)));
                    }
                    (_, Some(proj), Some(name)) => {
                        lines.push(format!("  • {} / {}  [{}]", ui::bold(proj), name, note));
                        lines.push(format!("    {}", ui::dim(&ws.local_root)));
                    }
                    _ => {
                        lines.push(format!("  • {}  [{}]", ws.local_root, note));
                    }
                }
            }
        }
        ui::card(&format!("Computer: {}", p.label), &lines);
        println!();
    }
    Ok(())
}

async fn cmd_start(dir: &Path) -> Result<()> {
    ensure_state_dir(dir)?;
    if !systemd_available() {
        ui::warn("systemd --user is not available here. Starting in foreground instead…");
        return cmd_run(dir).await;
    }
    ensure_personal_systemd_unit(dir)?;
    let sp = ui::Spinner::start("Starting Roxi background worker…");
    let ok = Command::new("systemctl")
        .args(["--user", "enable", "--now", UNIT_NAME])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        sp.finish_err("Failed to start roxi-agent.service. Check `roxicommander logs`.")
            .await;
        return Err(Error::Transport);
    }
    for _ in 0..15 {
        if daemon_is_reachable(dir) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    if let Ok(profiles) = load_profiles(dir).await
        && let Some(first) = profiles.iter().find(|p| p.enabled)
        && wait_until_online(dir, first.id, 10).await
    {
        sp.finish_ok(&format!("Worker running — \"{}\" is Online", first.label))
            .await;
        return Ok(());
    }
    sp.finish_ok("Worker service is running").await;
    Ok(())
}

async fn cmd_stop() -> Result<()> {
    if !systemd_available() {
        ui::warn("systemd --user is not available.");
        return Ok(());
    }
    let sp = ui::Spinner::start("Stopping Roxi background worker…");
    let ok = Command::new("systemctl")
        .args(["--user", "stop", UNIT_NAME])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        sp.finish_ok("Background worker stopped").await;
    } else {
        sp.finish_err("Could not stop roxi-agent.service").await;
    }
    Ok(())
}

async fn cmd_restart(dir: &Path) -> Result<()> {
    ensure_state_dir(dir)?;
    if !systemd_available() {
        ui::warn("systemd --user is not available. Run `roxicommander run` instead.");
        return Ok(());
    }
    ensure_personal_systemd_unit(dir)?;
    let sp = ui::Spinner::start("Restarting Roxi background worker…");
    let ok = Command::new("systemctl")
        .args(["--user", "restart", UNIT_NAME])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        sp.finish_err("Failed to restart roxi-agent.service").await;
        return Err(Error::Transport);
    }
    for _ in 0..15 {
        if daemon_is_reachable(dir) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    if let Ok(profiles) = load_profiles(dir).await
        && let Some(first) = profiles.iter().find(|p| p.enabled)
        && wait_until_online(dir, first.id, 10).await
    {
        sp.finish_ok(&format!("Worker restarted — \"{}\" is Online", first.label))
            .await;
        return Ok(());
    }
    sp.finish_ok("Worker restarted").await;
    Ok(())
}

fn cmd_logs() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        ui::info("Streaming live worker logs (press Ctrl+C to exit)…\n");
        let status = Command::new("journalctl")
            .args(["--user", "-u", UNIT_NAME, "-n", "30", "-f"])
            .status()?;
        if !status.success() {
            ui::warn("Could not read user journal. Is systemd running?");
        }
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        ui::info("Run `roxicommander run` in a terminal to view live worker logs on Windows.");
        Ok(())
    }
}

async fn cmd_run(dir: &Path) -> Result<()> {
    ensure_state_dir(dir)?;
    ui::banner("Running worker in foreground (Ctrl+C to stop)");
    ui::info(&format!("State directory: {}", dir.display()));
    println!();
    crate::daemon::run_personal(dir).await
}

fn cmd_help() {
    ui::banner("Simple commands for your computer");
    println!();
    ui::card(
        "Quick Commands",
        &[
            format!("{}          Open interactive menu", ui::bold_cyan("roxicommander")),
            format!(
                "{}    Connect this computer in 3 easy steps",
                ui::bold_cyan("roxicommander setup")
            ),
            format!(
                "{}    Approve folders from the web panel (no UUIDs)",
                ui::bold_cyan("roxicommander allow")
            ),
            format!(
                "{}   Show connection, worker & folders",
                ui::bold_cyan("roxicommander status")
            ),
            format!("{}    Start background worker", ui::bold_cyan("roxicommander start")),
            format!("{}     Stop background worker", ui::bold_cyan("roxicommander stop")),
            format!("{}  Restart background worker", ui::bold_cyan("roxicommander restart")),
            format!("{}     Watch live worker logs", ui::bold_cyan("roxicommander logs")),
            format!(
                "{}      Run worker directly in this terminal",
                ui::bold_cyan("roxicommander run")
            ),
            format!(
                "{} Remove an allowed folder locally",
                ui::bold_cyan("roxicommander disallow")
            ),
        ],
    );
    println!(
        "\n  {}\n",
        ui::dim("Optional: pass --dir PATH to use a custom state directory.")
    );
}
