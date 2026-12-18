use roxi_agent::{Error, Result, journal::Journal, profiles::Store, resources};
use std::path::Path;
use uuid::Uuid;
fn main() {
    #[cfg(target_os = "linux")]
    {
        let args: Vec<_> = std::env::args().skip(1).collect();
        if let [cmd, parent, unit] = args.as_slice() {
            if cmd == "native-mutation-worker" {
                let result = parent
                    .parse()
                    .map_err(|_| Error::Invalid)
                    .and_then(|p| roxi_agent::process::mutation_worker::child(p, unit));
                std::process::exit(if result.is_ok() { 0 } else { 1 });
            }
            if cmd == "native-process-probe" {
                let result = parent
                    .parse()
                    .map_err(|_| Error::Invalid)
                    .and_then(|p| roxi_agent::process::process_worker::child(p, unit));
                std::process::exit(if result.is_ok() { 0 } else { 1 });
            }
            if cmd == "native-read-worker" {
                let result = parent
                    .parse()
                    .map_err(|_| Error::Invalid)
                    .and_then(|p| roxi_agent::process::read_worker::child(p, unit));
                std::process::exit(if result.is_ok() { 0 } else { 1 });
            }
        }
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("Tokio runtime");
    if let Err(e) = runtime.block_on(run()) {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
async fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if roxi_agent::cli::try_dispatch(&args).await? {
        return Ok(());
    }
    match args.as_slice() {
        [cmd] if cmd == "--version" => println!("roxi-agent {}", env!("CARGO_PKG_VERSION")),
        [cmd, dir] if cmd == "init" => {
            let s = Store::open(Path::new(dir))?;
            println!("{}", s.installation_id()?);
        }
        [cmd, dir, origin, label] if cmd == "add-profile" => {
            let s = Store::open(Path::new(dir))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&s.create(origin, label)?).map_err(|_| Error::Invalid)?
            );
        }
        [cmd, dir] if cmd == "list" => {
            let s = Store::open(Path::new(dir))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&s.list()?).map_err(|_| Error::Invalid)?
            );
        }
        [cmd] if cmd == "capabilities" => println!(
            "{}",
            serde_json::to_string_pretty(&resources::capabilities()?).map_err(|_| Error::Invalid)?
        ),
        [cmd, dir] if cmd == "sample" => println!(
            "{}",
            serde_json::to_string_pretty(&resources::sample_own(Path::new(dir))?).map_err(|_| Error::Invalid)?
        ),
        [cmd, dir, id] if cmd == "record-sample" => {
            let s = Store::open(Path::new(dir))?;
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            s.load(id)?;
            let j = Journal::open(&s.profile_dir(id), id).await?;
            let seq = j.append_metric(&resources::sample_own(Path::new(dir))?).await?;
            println!("{seq}");
        }
        [cmd, dir, id] if cmd == "history" => {
            let s = Store::open(Path::new(dir))?;
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            s.load(id)?;
            let j = Journal::open(&s.profile_dir(id), id).await?;
            let rows = j.metric_page(0, 1000).await?;
            let entries=rows.iter().map(|(seq,body)|serde_json::json!({"sequence":seq,"sample":serde_json::from_str::<serde_json::Value>(body).ok()})).collect::<Vec<_>>();
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"gap_before_first":rows.first().is_some_and(|(seq,_)|*seq>1),"entries":entries})
                )
                .map_err(|_| Error::Invalid)?
            );
        }
        [cmd] if cmd == "limits" => println!(
            "{}",
            serde_json::to_string_pretty(&resources::kernel_limits()?).map_err(|_| Error::Invalid)?
        ),
        [cmd, dir, id, count] if cmd == "watch" => {
            let count: u32 = count.parse().map_err(|_| Error::Invalid)?;
            if !(1..=120).contains(&count) {
                return Err(Error::Invalid);
            }
            let s = Store::open(Path::new(dir))?;
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            s.load(id)?;
            let journal = Journal::open(&s.profile_dir(id), id).await?;
            let mut previous = None;
            for i in 0..count {
                let sample = resources::sample_own(Path::new(dir))?;
                let alerts = resources::alerts(&sample, previous.as_ref(), 2 * 1024 * 1024 * 1024, 256 * 1024 * 1024);
                let seq = journal.append_metric(&sample).await?;
                println!(
                    "{}",
                    serde_json::json!({"sequence":seq,"sample":&sample,"alerts":alerts})
                );
                previous = Some(sample);
                if i + 1 < count {
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                }
            }
        }
        [cmd, dir, id, ca] if cmd == "trust-ca" => {
            let s = Store::open(Path::new(dir))?;
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let mut f = std::fs::File::open(ca)?;
            let mut b = Vec::new();
            use std::io::Read;
            (&mut f).take(32769).read_to_end(&mut b)?;
            s.set_trust_anchor(id, &b)?;
        }
        [cmd, dir, origin, label] if cmd == "connect" => {
            let id = roxi_agent::daemon::enrollment::create(Path::new(dir), origin, label).await?;
            browser_enrollment(Path::new(dir), id, false).await?;
        }
        [cmd, dir, id]
            if matches!(
                cmd.as_str(),
                "connect-resume" | "connect-certificate" | "connect-cancel"
            ) =>
        {
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            browser_enrollment(Path::new(dir), id, cmd == "connect-cancel").await?;
        }
        [cmd, dir, id] if cmd == "pair" => {
            let s = Store::open(Path::new(dir))?;
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let p = s.load(id)?;
            let tls = roxi_agent::connections::tls::profile_tls(&s, id)?;
            let c = roxi_agent::connections::credentials::CredentialClient::new(&p.origin, (*tls).clone())?;
            let offer = c.begin(&s, id).await?;
            println!(
                "Server: {}\nPairing code: {}\nFingerprint: {}\nApprove in the signed-in web panel, then type YES.",
                p.origin, offer.code, offer.fingerprint
            );
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "YES" {
                return Err(Error::Authentication);
            }
            let binding = c.claim(&s, id, &offer).await?;
            let access = c.refresh(&s, id).await?;
            println!(
                "Enrolled device {} for account {}. Run enable to opt in to connections.",
                binding.device_id, access.principal.user_id
            );
        }
        [cmd, dir, id] if cmd == "enable" || cmd == "disable" => {
            let s = Store::open(Path::new(dir))?;
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            s.set_enabled(id, cmd == "enable")?;
        }
        [cmd, dir, id, lane] if cmd == "pilot-switch" => {
            use roxi_agent::daemon::control::{self, PilotLane, Request};
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let lane = match lane.as_str() {
                "read" => PilotLane::Read,
                "mutation" => PilotLane::Mutation,
                _ => return Err(Error::Invalid),
            };
            let reply = control::request(Path::new(dir), &Request::SwitchPilot { profile_id, lane }).await?;
            println!("{}", serde_json::to_string_pretty(&reply).map_err(|_| Error::Invalid)?);
            if !reply.ok {
                return Err(Error::Conflict);
            }
        }
        #[cfg(target_os = "linux")]
        [cmd, dir] if cmd == "daemon-process-pilot-isolated" => {
            roxi_agent::daemon::run_isolated_process_pilot(
                Path::new(dir),
                &std::env::current_exe()?,
                std::future::pending(),
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, job] if cmd == "process-pilot-reconcile" => {
            process_pilot_request(
                Path::new(dir),
                roxi_agent::daemon::process_pilot::Request::Reconcile {
                    profile_id: Uuid::parse_str(id).map_err(|_| Error::Invalid)?,
                    job_id: Uuid::parse_str(job).map_err(|_| Error::Invalid)?,
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, job, root] if cmd == "process-pilot-inspect" => {
            process_pilot_request(
                Path::new(dir),
                roxi_agent::daemon::process_pilot::Request::Inspect {
                    profile_id: Uuid::parse_str(id).map_err(|_| Error::Invalid)?,
                    job_id: Uuid::parse_str(job).map_err(|_| Error::Invalid)?,
                    root: root.clone(),
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id] if matches!(cmd.as_str(), "process-pilot-status" | "process-pilot-close") => {
            use roxi_agent::daemon::process_pilot::Request;
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            process_pilot_request(
                Path::new(dir),
                if cmd == "process-pilot-status" {
                    Request::Status { profile_id }
                } else {
                    Request::Close { profile_id }
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, consent] if cmd == "process-pilot-approve" => {
            use roxi_agent::daemon::{control, process_pilot::Request};
            use std::io::IsTerminal;
            if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                return Err(Error::Authentication);
            }
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let consent_id = Uuid::parse_str(consent).map_err(|_| Error::Invalid)?;
            let r = control::request(
                Path::new(dir),
                &control::Request::ProcessPilot {
                    request: Request::Status { profile_id },
                },
            )
            .await?;
            let data = r.data.filter(|_| r.ok).ok_or(Error::Authentication)?;
            let c = data
                .get("consent")
                .filter(|c| c["id"] == consent_id.to_string())
                .ok_or(Error::Authentication)?;
            let digest = c["approval"]["digest"]
                .as_str()
                .ok_or(Error::Authentication)?
                .to_owned();
            println!(
                "{}\nApprove this exact fixed process? Type YES.",
                serde_json::to_string_pretty(&c["approval"]).map_err(|_| Error::Invalid)?
            );
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "YES" {
                return Err(Error::Authentication);
            }
            process_pilot_request(
                Path::new(dir),
                Request::Approve {
                    profile_id,
                    consent_id,
                    digest,
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir] if cmd == "daemon-mutation-pilot-isolated" => {
            roxi_agent::daemon::run_isolated_mutation_pilot(
                Path::new(dir),
                &std::env::current_exe()?,
                std::future::pending(),
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id]
            if matches!(
                cmd.as_str(),
                "mutation-pilot-open" | "mutation-pilot-status" | "mutation-pilot-close"
            ) =>
        {
            use roxi_agent::daemon::mutation_pilot::Request;
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            mutation_pilot_request(
                Path::new(dir),
                match cmd.as_str() {
                    "mutation-pilot-open" => Request::Open { profile_id },
                    "mutation-pilot-close" => Request::Close { profile_id },
                    _ => Request::Status { profile_id },
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, job] if matches!(cmd.as_str(), "mutation-pilot-inspect" | "mutation-pilot-reconcile") => {
            use roxi_agent::daemon::mutation_pilot::Request;
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let job_id = Uuid::parse_str(job).map_err(|_| Error::Invalid)?;
            mutation_pilot_request(
                Path::new(dir),
                if cmd == "mutation-pilot-inspect" {
                    Request::Inspect { profile_id, job_id }
                } else {
                    Request::Reconcile { profile_id, job_id }
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, consent, root] if cmd == "mutation-pilot-approve" => {
            use roxi_agent::daemon::{control, mutation_pilot::Request};
            use std::io::IsTerminal;
            if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                return Err(Error::Authentication);
            }
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let consent_id = Uuid::parse_str(consent).map_err(|_| Error::Invalid)?;
            let reply = control::request(
                Path::new(dir),
                &control::Request::MutationPilot {
                    request: Request::Status { profile_id },
                },
            )
            .await?;
            let data = reply.data.filter(|_| reply.ok).ok_or(Error::Authentication)?;
            let offer = data
                .get("consent")
                .filter(|c| c["id"].as_str() == Some(consent))
                .ok_or(Error::Authentication)?;
            println!(
                "{}\nLocal workspace: {root:?}\nApprove this exact mutation? Type YES.",
                serde_json::to_string_pretty(&offer["offer"]).map_err(|_| Error::Invalid)?
            );
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "YES" {
                return Err(Error::Authentication);
            }
            mutation_pilot_request(
                Path::new(dir),
                Request::Approve {
                    profile_id,
                    consent_id,
                    root: root.clone(),
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, project, job] if cmd == "mutation-pilot-cancel" => {
            mutation_pilot_request(
                Path::new(dir),
                roxi_agent::daemon::mutation_pilot::Request::Cancel {
                    profile_id: Uuid::parse_str(id).map_err(|_| Error::Invalid)?,
                    project_id: Uuid::parse_str(project).map_err(|_| Error::Invalid)?,
                    job_id: Uuid::parse_str(job).map_err(|_| Error::Invalid)?,
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir] if cmd == "daemon-read-pilot-isolated" => {
            roxi_agent::daemon::run_isolated_read_pilot(
                Path::new(dir),
                &std::env::current_exe()?,
                std::future::pending(),
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir] if cmd == "daemon-read-pilot" => roxi_agent::daemon::run_read_pilot(Path::new(dir)).await?,
        [cmd, dir] if cmd == "daemon-personal" => roxi_agent::daemon::run_personal(Path::new(dir)).await?,
        [cmd, dir, id] if cmd == "owner-policy-show" => {
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let policy = roxi_agent::cli::policy_show_live(Path::new(dir), id).await?;
            println!("{}", serde_json::to_string_pretty(&policy).map_err(|_| Error::Invalid)?);
        }
        [cmd, dir, id, read_f, write_f, proc_f, shell_f] if cmd == "owner-policy-set-flags" => {
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let parse_bool = |v: &str| match v {
                "true" => Ok(true),
                "false" => Ok(false),
                _ => Err(Error::Invalid),
            };
            let policy = roxi_agent::cli::policy_set_flags_live(
                Path::new(dir),
                id,
                parse_bool(read_f)?,
                parse_bool(write_f)?,
                parse_bool(proc_f)?,
                parse_bool(shell_f)?,
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&policy).map_err(|_| Error::Invalid)?);
        }
        [cmd, dir, id, project_id, workspace_id, binding_id, local_path] if cmd == "owner-policy-set-root" => {
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let project_id = Uuid::parse_str(project_id).map_err(|_| Error::Invalid)?;
            let workspace_id = Uuid::parse_str(workspace_id).map_err(|_| Error::Invalid)?;
            let binding_id = Uuid::parse_str(binding_id).map_err(|_| Error::Invalid)?;
            let policy = roxi_agent::cli::policy_set_root_live(
                Path::new(dir),
                id,
                project_id,
                workspace_id,
                binding_id,
                Path::new(local_path),
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&policy).map_err(|_| Error::Invalid)?);
        }
        [cmd, dir, id, binding_id] if cmd == "owner-policy-remove-root" => {
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let binding_id = Uuid::parse_str(binding_id).map_err(|_| Error::Invalid)?;
            let policy = roxi_agent::cli::policy_remove_root_live(Path::new(dir), id, binding_id).await?;
            println!("{}", serde_json::to_string_pretty(&policy).map_err(|_| Error::Invalid)?);
        }
        #[cfg(target_os = "linux")]
        [cmd, dir] if cmd == "daemon" => roxi_agent::daemon::run(Path::new(dir)).await?,
        [cmd, dir] if cmd == "monitor-history" => {
            let entries = roxi_agent::daemon::history(Path::new(dir), 0, 1000).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&entries).map_err(|_| Error::Invalid)?
            );
        }
        #[cfg(target_os = "linux")]
        [cmd] if cmd == "diagnostic-child" => roxi_agent::process::child().await?,
        #[cfg(target_os = "linux")]
        [cmd, n] if cmd == "worker-probe" => {
            let n = n.parse().map_err(|_| Error::Invalid)?;
            let result = roxi_agent::process::run_pool(n).await?;
            println!("{}", serde_json::to_string_pretty(&result).map_err(|_| Error::Invalid)?);
        }
        [cmd, root, path] if cmd == "read-file" => {
            let ws = roxi_agent::filesystem::Workspace::open(Path::new(root))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&ws.read(path)?).map_err(|_| Error::Invalid)?
            );
        }
        [cmd, root, query, files @ ..] if cmd == "search-files" => {
            let ws = roxi_agent::filesystem::Workspace::open(Path::new(root))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&ws.search(files, query)?).map_err(|_| Error::Invalid)?
            );
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id]
            if matches!(
                cmd.as_str(),
                "read-pilot-open" | "read-pilot-status" | "read-pilot-close" | "read-pilot-reconcile"
            ) =>
        {
            use roxi_agent::daemon::read_pilot::Request;
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let request = match cmd.as_str() {
                "read-pilot-open" => Request::Open { profile_id },
                "read-pilot-close" => Request::Close { profile_id },
                "read-pilot-reconcile" => Request::Reconcile { profile_id },
                _ => Request::Status { profile_id },
            };
            read_pilot_request(Path::new(dir), request).await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, job] if cmd == "read-pilot-inspect" => {
            read_pilot_request(
                Path::new(dir),
                roxi_agent::daemon::read_pilot::Request::Inspect {
                    profile_id: Uuid::parse_str(id).map_err(|_| Error::Invalid)?,
                    job_id: Uuid::parse_str(job).map_err(|_| Error::Invalid)?,
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, consent, root] if cmd == "read-pilot-approve" => {
            use roxi_agent::daemon::{control, read_pilot::Request};
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let consent_id = Uuid::parse_str(consent).map_err(|_| Error::Invalid)?;
            let reply = control::request(
                Path::new(dir),
                &control::Request::ReadPilot {
                    request: Request::Status { profile_id },
                },
            )
            .await?;
            let data = reply.data.filter(|_| reply.ok).ok_or(Error::Authentication)?;
            let offer = data
                .get("consent")
                .filter(|c| c["id"].as_str() == Some(consent))
                .ok_or(Error::Authentication)?;
            println!(
                "{}\nLocal workspace: {root}\nApprove this exact read/search operation? Type YES.",
                serde_json::to_string_pretty(&offer["offer"]).map_err(|_| Error::Invalid)?
            );
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "YES" {
                return Err(Error::Authentication);
            }
            read_pilot_request(
                Path::new(dir),
                Request::Approve {
                    profile_id,
                    consent_id,
                    root: root.clone(),
                },
            )
            .await?;
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, project, job] if cmd == "read-pilot-cancel" => {
            read_pilot_request(
                Path::new(dir),
                roxi_agent::daemon::read_pilot::Request::Cancel {
                    profile_id: Uuid::parse_str(id).map_err(|_| Error::Invalid)?,
                    project_id: Uuid::parse_str(project).map_err(|_| Error::Invalid)?,
                    job_id: Uuid::parse_str(job).map_err(|_| Error::Invalid)?,
                },
            )
            .await?;
        }
        [cmd, dir] if cmd == "profile-status" => {
            let r = roxi_agent::daemon::control::request(Path::new(dir), &roxi_agent::daemon::control::Request::Status)
                .await?;
            println!("{}", serde_json::to_string_pretty(&r).map_err(|_| Error::Invalid)?);
            if !r.ok {
                return Err(Error::Conflict);
            }
        }
        [cmd, dir, id] if matches!(cmd.as_str(), "connect-profile" | "disconnect-profile" | "retry-profile") => {
            use roxi_agent::daemon::control::Request;
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let req = match cmd.as_str() {
                "connect-profile" => Request::Connect { profile_id },
                "disconnect-profile" => Request::Disconnect { profile_id },
                _ => Request::Retry { profile_id },
            };
            let r = roxi_agent::daemon::control::request(Path::new(dir), &req).await?;
            println!("{}", serde_json::to_string_pretty(&r).map_err(|_| Error::Invalid)?);
            if !r.ok {
                return Err(Error::Conflict);
            }
        }
        #[cfg(target_os = "linux")]
        [
            cmd,
            dir,
            profile,
            job,
            project,
            workspace,
            actor,
            root,
            cwd,
            runtime_ms,
            output_limit,
        ] if cmd == "run-process-local" => {
            use roxi_agent::{
                jobs::process::{LocalProcessOwner, ProcessRecipe, ProcessRequest},
                journal::{JobIdentity, TerminalState},
                process::process_worker::ProcessControl,
            };
            use std::{io::IsTerminal, sync::Arc};
            if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                return Err(Error::Authentication);
            }
            let id = |v: &str| Uuid::parse_str(v).map_err(|_| Error::Invalid);
            let identity = JobIdentity {
                id: id(job)?,
                project_id: id(project)?,
                workspace_id: id(workspace)?,
                actor_id: actor.parse().map_err(|_| Error::Invalid)?,
            };
            let request = ProcessRequest::StartProcess {
                recipe: ProcessRecipe::WorkspaceProbeV1,
                cwd: cwd.clone(),
                runtime_ms: runtime_ms.parse().map_err(|_| Error::Invalid)?,
                output_limit_bytes: output_limit.parse().map_err(|_| Error::Invalid)?,
                executable: None,
                shell_command: None,
                verify: None,
                git_ops: None,
                patch_verify: None,
                service_inspect: None,
            };
            let owner = LocalProcessOwner::new(Store::open(Path::new(dir))?, &std::env::current_exe()?)?;
            let control = Arc::new(ProcessControl::default());
            let cancel = control.clone();
            let receipt = owner
                .execute(id(profile)?, identity, Path::new(root), request, control, |approval| {
                    println!(
                        "{}\nApprove this exact fixed local workspace probe? Type YES.",
                        serde_json::to_string_pretty(approval).map_err(|_| Error::Invalid)?
                    );
                    let mut answer = String::new();
                    std::io::stdin().read_line(&mut answer)?;
                    if answer.trim() != "YES" {
                        return Err(Error::Authentication);
                    }
                    tokio::spawn(async move {
                        if tokio::signal::ctrl_c().await.is_ok() {
                            cancel.cancel();
                        }
                    });
                    Ok(())
                })
                .await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&receipt).map_err(|_| Error::Invalid)?
            );
            if receipt.state != TerminalState::Succeeded {
                return Err(Error::ProcessExited);
            }
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, profile, job, root] if cmd == "run-managed-process" => {
            use roxi_agent::{
                connections::managed_process::ManagedProcessSession, jobs::process::LocalProcessOwner,
                journal::TerminalState, process::process_worker::ProcessControl,
            };
            use std::{io::IsTerminal, sync::Arc};
            if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                return Err(Error::Authentication);
            }
            let id = Uuid::parse_str(profile).map_err(|_| Error::Invalid)?;
            let job = Uuid::parse_str(job).map_err(|_| Error::Invalid)?;
            let owner = LocalProcessOwner::new(Store::open(Path::new(dir))?, &std::env::current_exe()?)?;
            let mut session = ManagedProcessSession::open_local(owner.store(), id).await?;
            let offer = session.offer(job).await?;
            let control = Arc::new(ProcessControl::default());
            let cancel = control.clone();
            let receipt = owner
                .execute_managed(session, offer, Path::new(root), control, |approval| {
                    println!(
                        "{}\nApprove this exact managed workspace probe? Type YES.",
                        serde_json::to_string_pretty(approval).map_err(|_| Error::Invalid)?
                    );
                    let mut answer = String::new();
                    std::io::stdin().read_line(&mut answer)?;
                    if answer.trim() != "YES" {
                        return Err(Error::Authentication);
                    }
                    tokio::spawn(async move {
                        if tokio::signal::ctrl_c().await.is_ok() {
                            cancel.cancel();
                        }
                    });
                    Ok(())
                })
                .await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&receipt).map_err(|_| Error::Invalid)?
            );
            if receipt.state != TerminalState::Succeeded {
                return Err(Error::ProcessExited);
            }
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, profile, job] if cmd == "reconcile-managed-process" => {
            use roxi_agent::{connections::managed_process::ManagedProcessSession, jobs::process::LocalProcessOwner};
            let id = Uuid::parse_str(profile).map_err(|_| Error::Invalid)?;
            let job = Uuid::parse_str(job).map_err(|_| Error::Invalid)?;
            let owner = LocalProcessOwner::new(Store::open(Path::new(dir))?, &std::env::current_exe()?)?;
            let session = ManagedProcessSession::open_local(owner.store(), id).await?;
            owner.reconcile_managed(session, job).await?;
            println!("Durable process state reconciled; no execution performed.");
        }
        [cmd, dir, profile, job, project, workspace, actor] if cmd == "process-receipt-local" => {
            use roxi_agent::journal::JobIdentity;
            let id = |v: &str| Uuid::parse_str(v).map_err(|_| Error::Invalid);
            let store = Store::open(Path::new(dir))?;
            let profile = id(profile)?;
            store.load(profile)?;
            let identity = JobIdentity {
                id: id(job)?,
                project_id: id(project)?,
                workspace_id: id(workspace)?,
                actor_id: actor.parse().map_err(|_| Error::Invalid)?,
            };
            let journal = Journal::open_process(&store.profile_dir(profile), profile).await?;
            journal.recover_after_process_restart().await?;
            let audit = journal.audit(identity).await?;
            let state = audit.last().map(|(_, event, _)| event.as_str()).ok_or(Error::Invalid)?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"state":state,"receipt":journal.receipt(identity).await?})
                )
                .map_err(|_| Error::Invalid)?
            );
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, profile, job, project, workspace, actor, root] if cmd == "mutate-file-isolated-local" => {
            use roxi_agent::{
                jobs::mutation::LocalMutationOwner, journal::JobIdentity, process::mutation_worker::MutationControl,
            };
            use std::{io::Read, sync::Arc};
            let id = |v: &str| Uuid::parse_str(v).map_err(|_| Error::Invalid);
            let identity = JobIdentity {
                id: id(job)?,
                project_id: id(project)?,
                workspace_id: id(workspace)?,
                actor_id: actor.parse().map_err(|_| Error::Invalid)?,
            };
            let mut input = Vec::new();
            std::io::stdin().take(65537).read_to_end(&mut input)?;
            if input.len() > 65536 {
                return Err(Error::Capacity);
            }
            let operation: roxi_agent::filesystem::Mutation =
                serde_json::from_slice(&input).map_err(|_| Error::Invalid)?;
            let owner = LocalMutationOwner::new(Store::open(Path::new(dir))?, &std::env::current_exe()?)?;
            let receipt = owner
                .execute(
                    id(profile)?,
                    identity,
                    Path::new(root),
                    operation,
                    Arc::new(MutationControl::default()),
                )
                .await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&receipt).map_err(|_| Error::Invalid)?
            );
            if receipt.state != roxi_agent::journal::TerminalState::Succeeded {
                return Err(Error::ProcessExited);
            }
        }
        [cmd, root] if cmd == "mutate-file-local" => {
            use std::io::Read;
            let ws = roxi_agent::filesystem::Workspace::open(Path::new(root))?;
            let mut input = Vec::new();
            std::io::stdin().take(65537).read_to_end(&mut input)?;
            if input.len() > 65536 {
                return Err(Error::Capacity);
            }
            let mutation: roxi_agent::filesystem::Mutation =
                serde_json::from_slice(&input).map_err(|_| Error::Invalid)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&mutation.apply_local(&ws)?).map_err(|_| Error::Invalid)?
            );
        }
        [cmd, root, path, revision] if cmd == "edit-file-local" => {
            use std::io::Read;
            let ws = roxi_agent::filesystem::Workspace::open(Path::new(root))?;
            let mut input = Vec::new();
            std::io::stdin().take(1024 * 1024 + 1).read_to_end(&mut input)?;
            if input.len() > 1024 * 1024 {
                return Err(Error::Capacity);
            }
            let content = String::from_utf8(input).map_err(|_| Error::Invalid)?;
            let expected = if revision == "new" {
                None
            } else {
                Some(revision.as_str())
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&ws.edit_local(path, expected, &content)?).map_err(|_| Error::Invalid)?
            );
        }
        #[cfg(target_os = "linux")]
        [cmd] if cmd == "sandbox-status" => {
            let capabilities = roxi_agent::process::sandbox_capabilities().await?;
            let slots = roxi_agent::process::sandbox_slots()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({"capabilities":capabilities,"slots":slots}))
                    .map_err(|_| Error::Invalid)?
            );
        }
        #[cfg(target_os = "linux")]
        [cmd, root, image, seconds, entry, args @ ..] if cmd == "run-sandbox-local" => {
            let seconds = seconds.parse().map_err(|_| Error::Invalid)?;
            let receipt = roxi_agent::process::run_local(Path::new(root), image, entry, args, seconds).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&receipt).map_err(|_| Error::Invalid)?
            );
            if receipt.exit_code != Some(0) || receipt.outer_timeout {
                return Err(Error::ProcessExited);
            }
        }
        #[cfg(target_os = "linux")]
        [cmd, root, image, seconds, entry, args @ ..] if cmd == "run-developer-local" => {
            use std::io::IsTerminal;
            if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                return Err(Error::Authentication);
            }
            let seconds = seconds.parse().map_err(|_| Error::Invalid)?;
            let receipt =
                roxi_agent::process::start_developer_local(Path::new(root), image, entry, args, seconds, |approval| {
                    println!(
                        "{}\nApprove this exact isolated executable and argv? Type YES.",
                        serde_json::to_string_pretty(approval).map_err(|_| Error::Invalid)?
                    );
                    let mut answer = String::new();
                    std::io::stdin().read_line(&mut answer)?;
                    if answer.trim() != "YES" {
                        return Err(Error::Authentication);
                    }
                    Ok(())
                })?
                .wait_interruptible()
                .await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&receipt).map_err(|_| Error::Invalid)?
            );
            if receipt.exit_code != Some(0) || receipt.outer_timeout {
                return Err(Error::ProcessExited);
            }
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, job, root] if cmd == "run-managed-mutation" => {
            use roxi_agent::{
                connections::managed_mutation::ManagedMutationSession, jobs::mutation::LocalMutationOwner,
                process::mutation_worker::MutationControl,
            };
            use std::{io::IsTerminal, sync::Arc};
            if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                return Err(Error::Authentication);
            }
            let owner = LocalMutationOwner::new(Store::open(Path::new(dir))?, &std::env::current_exe()?)?;
            let profile = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let job = Uuid::parse_str(job).map_err(|_| Error::Invalid)?;
            let mut session = ManagedMutationSession::open_local(owner.store(), profile).await?;
            let offer = session.offer(job).await?;
            let receipt = owner
                .execute_managed_with_approval(
                    session,
                    offer,
                    Path::new(root),
                    Arc::new(MutationControl::default()),
                    |offer| {
                        println!(
                            "{}\nApprove this exact file mutation in the selected local root? Type YES.",
                            serde_json::to_string_pretty(offer).map_err(|_| Error::Invalid)?
                        );
                        let mut answer = String::new();
                        std::io::stdin().read_line(&mut answer)?;
                        if answer.trim() != "YES" {
                            return Err(Error::Authentication);
                        }
                        Ok(())
                    },
                )
                .await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&receipt).map_err(|_| Error::Invalid)?
            );
            if receipt.state != roxi_agent::journal::TerminalState::Succeeded {
                return Err(Error::ProcessExited);
            }
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, job] if cmd == "reconcile-managed-mutation" => {
            use roxi_agent::{
                connections::managed_mutation::ManagedMutationSession, jobs::mutation::LocalMutationOwner,
            };
            let owner = LocalMutationOwner::new(Store::open(Path::new(dir))?, &std::env::current_exe()?)?;
            let profile = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let job = Uuid::parse_str(job).map_err(|_| Error::Invalid)?;
            let session = ManagedMutationSession::open_local(owner.store(), profile).await?;
            owner.reconcile_managed(session, job).await?;
            println!("Mutation receipt acknowledged; no execution performed.");
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id, job, root] if matches!(cmd.as_str(), "run-read-intent" | "run-read-intent-isolated") => {
            use roxi_agent::{
                jobs::{read::wire, supervisor::ReadSupervisor},
                scheduler::Scope,
            };
            let store = Store::open(Path::new(dir))?;
            let mut supervisor = if cmd == "run-read-intent-isolated" {
                ReadSupervisor::isolated_local(store, &std::env::current_exe()?)?
            } else {
                ReadSupervisor::local_read(store)?
            };
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let job = Uuid::parse_str(job).map_err(|_| Error::Invalid)?;
            let p = supervisor.store().load(id)?;
            let tls = roxi_agent::connections::tls::profile_tls(supervisor.store(), id)?;
            let c = roxi_agent::connections::credentials::CredentialClient::new(&p.origin, (*tls).clone())?;
            let access = c.refresh(supervisor.store(), id).await?;
            let offer = c.read_offer(supervisor.store(), id, &access, job).await?;
            supervisor.register(id, &access.principal, &offer, Path::new(root))?;
            println!(
                "{}\nApprove this exact read/search request? Type YES.",
                serde_json::to_string_pretty(&offer).map_err(|_| Error::Invalid)?
            );
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "YES" {
                return Err(Error::Authentication);
            }
            let started = std::time::Instant::now();
            let lease = c.claim_read(supervisor.store(), id, &access, &offer).await?;
            let scope = Scope {
                profile: id,
                project: offer.project_id,
            };
            let identity = offer.identity();
            let digest = offer.supervised_digest(lease.dispatch_id);
            let dispatch = lease.dispatch_id;
            supervisor.submit(id, &access.principal, offer, lease, started).await?;
            loop {
                let admission = supervisor.local_admission()?;
                supervisor.pump(admission).await?;
                if supervisor.counts() == (0, 0) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            let receipt = wire(
                &supervisor
                    .receipt(scope, identity, &digest)
                    .await?
                    .ok_or(Error::Conflict)?,
            )?;
            let ack = c
                .complete_read(supervisor.store(), id, &access, job, dispatch, &receipt)
                .await?;
            supervisor.acknowledge(scope, identity, &digest).await?;
            println!("{}", serde_json::to_string_pretty(&ack).map_err(|_| Error::Invalid)?);
        }
        #[cfg(target_os = "linux")]
        [cmd, dir, id] if cmd == "reconcile-read-receipts" => {
            let mut supervisor =
                roxi_agent::jobs::supervisor::ReadSupervisor::local_read(Store::open(Path::new(dir))?)?;
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let p = supervisor.store().load(id)?;
            let tls = roxi_agent::connections::tls::profile_tls(supervisor.store(), id)?;
            let c = roxi_agent::connections::credentials::CredentialClient::new(&p.origin, (*tls).clone())?;
            let access = c.refresh(supervisor.store(), id).await?;
            let report = supervisor.reconcile_http(id, &c, &access).await?;
            println!(
                "{}",
                serde_json::json!({"reconciled":report.reconciled,"deferred":report.deferred,"unknown_jobs":report.unknown_jobs.len()})
            );
        }
        [cmd, dir, id, job] if cmd == "retry-read-receipt" => {
            let s = Store::open(Path::new(dir))?;
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let job = Uuid::parse_str(job).map_err(|_| Error::Invalid)?;
            let p = s.load(id)?;
            let tls = roxi_agent::connections::tls::profile_tls(&s, id)?;
            let c = roxi_agent::connections::credentials::CredentialClient::new(&p.origin, (*tls).clone())?;
            let access = c.refresh(&s, id).await?;
            let offer = c.read_offer(&s, id, &access, job).await?;
            if !matches!(offer.state.as_str(), "claimed" | "succeeded" | "failed") {
                return Err(Error::Conflict);
            }
            let lease = offer.dispatch_id.ok_or(Error::Conflict)?;
            let journal = Journal::open(&s.profile_dir(id), id).await?;
            let receipt = match journal
                .receipt_bound(offer.identity(), &offer.supervised_digest(lease))
                .await?
            {
                Some(r) => r,
                None => journal
                    .receipt_bound(offer.identity(), &offer.local_digest(lease))
                    .await?
                    .ok_or(Error::Conflict)?,
            };
            let receipt = roxi_agent::jobs::read::wire(&receipt)?;
            let ack = c.complete_read(&s, id, &access, job, lease, &receipt).await?;
            journal.mark_reconciled(job).await?;
            println!("{}", serde_json::to_string_pretty(&ack).map_err(|_| Error::Invalid)?);
        }
        [cmd, dir, id] if cmd == "tls-csr" || cmd == "tls-status" => {
            use roxi_agent::daemon::certificates::{CertificateRequest, local_request};
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let req = if cmd == "tls-csr" {
                CertificateRequest::Csr { profile_id }
            } else {
                CertificateRequest::Status { profile_id }
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&local_request(Path::new(dir), req).await?).map_err(|_| Error::Invalid)?
            );
        }
        [cmd, dir, id, generation, arg] if matches!(cmd.as_str(), "tls-import" | "tls-activate" | "tls-pin-proof") => {
            use roxi_agent::daemon::certificates::{CertificateRequest, local_request};
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let generation = Uuid::parse_str(generation).map_err(|_| Error::Invalid)?;
            let req = match cmd.as_str() {
                "tls-import" => {
                    use std::io::Read;
                    let mut der = Vec::new();
                    std::fs::File::open(arg)?.take(32769).read_to_end(&mut der)?;
                    if der.len() > 32768 {
                        return Err(Error::Capacity);
                    }
                    CertificateRequest::Import {
                        profile_id,
                        generation,
                        certificate_hex: hex::encode(der),
                    }
                }
                "tls-activate" => CertificateRequest::Activate {
                    profile_id,
                    generation,
                    fingerprint: arg.clone(),
                },
                _ => CertificateRequest::PinProof {
                    profile_id,
                    generation,
                    organization_id: Uuid::parse_str(arg).map_err(|_| Error::Invalid)?,
                },
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&local_request(Path::new(dir), req).await?).map_err(|_| Error::Invalid)?
            );
        }
        [cmd, dir, id, generation, org, old] if cmd == "tls-rotation-proof" => {
            use roxi_agent::daemon::certificates::{CertificateRequest, local_request};
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let generation = Uuid::parse_str(generation).map_err(|_| Error::Invalid)?;
            let organization_id = Uuid::parse_str(org).map_err(|_| Error::Invalid)?;
            let req = CertificateRequest::RotationProof {
                profile_id,
                generation,
                organization_id,
                old_fingerprint: old.clone(),
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&local_request(Path::new(dir), req).await?).map_err(|_| Error::Invalid)?
            );
        }
        [cmd, dir, id, generation] if cmd == "tls-discard" => {
            use roxi_agent::daemon::certificates::{CertificateRequest, local_request};
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let generation = Uuid::parse_str(generation).map_err(|_| Error::Invalid)?;
            println!(
                "Discard inactive TLS generation {generation} from profile {profile_id}? Do not discard an issuer-approved pending certificate. Type YES."
            );
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "YES" {
                return Err(Error::Authentication);
            }
            local_request(Path::new(dir), CertificateRequest::Discard { profile_id, generation }).await?;
            println!("Inactive generation discarded.");
        }
        [cmd, dir, id, org, issuer] if cmd == "tls-configure-managed" => {
            use roxi_agent::daemon::certificates::{CertificateRequest, local_request};
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let organization_id = Uuid::parse_str(org).map_err(|_| Error::Invalid)?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &local_request(
                        Path::new(dir),
                        CertificateRequest::ConfigureManaged {
                            profile_id,
                            organization_id,
                            issuer_origin: issuer.clone()
                        }
                    )
                    .await?
                )
                .map_err(|_| Error::Invalid)?
            );
        }
        [cmd, dir, id] if cmd == "tls-prepare-managed" || cmd == "tls-expiry" => {
            use roxi_agent::daemon::certificates::{CertificateRequest, local_request};
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let req = if cmd == "tls-expiry" {
                CertificateRequest::Expiry { profile_id }
            } else {
                CertificateRequest::PrepareManaged { profile_id }
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&local_request(Path::new(dir), req).await?).map_err(|_| Error::Invalid)?
            );
        }
        [cmd, dir, id, expected] if cmd == "tls-prepare-recovery" => {
            use roxi_agent::daemon::certificates::{CertificateRequest, local_request};
            let profile_id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            println!(
                "Replace the pending issuance request? Profile must be disabled. Verify the current server fingerprint (or none) independently. This requires new owner approval. Type YES."
            );
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "YES" {
                return Err(Error::Authentication);
            }
            let expected_fingerprint = if expected == "none" {
                None
            } else {
                Some(expected.clone())
            };
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &local_request(
                        Path::new(dir),
                        CertificateRequest::PrepareRecovery {
                            profile_id,
                            expected_fingerprint
                        }
                    )
                    .await?
                )
                .map_err(|_| Error::Invalid)?
            );
        }
        _ => {
            eprintln!(
                "Usage: roxi-agent --version | init DIR | add-profile DIR HTTPS_ORIGIN LABEL | list DIR | capabilities | sample DIR | record-sample DIR PROFILE_ID | history DIR PROFILE_ID | limits | watch DIR PROFILE_ID COUNT | trust-ca DIR PROFILE_ID CA_DER | connect DIR HTTPS_ORIGIN LABEL | connect-resume DIR PROFILE_ID | connect-certificate DIR PROFILE_ID | connect-cancel DIR PROFILE_ID | pair DIR PROFILE_ID | enable/disable DIR PROFILE_ID | daemon DIR | daemon-read-pilot[-isolated] DIR (loopback testing only) | daemon-process-pilot-isolated DIR | process-pilot-inspect DIR PROFILE JOB ROOT | process-pilot-status/close DIR PROFILE | process-pilot-reconcile DIR PROFILE JOB | process-pilot-approve DIR PROFILE CONSENT | daemon-mutation-pilot-isolated DIR | pilot-switch DIR PROFILE read|mutation | mutation-pilot-inspect/reconcile DIR PROFILE JOB | mutation-pilot-open/status/close DIR PROFILE | mutation-pilot-approve DIR PROFILE CONSENT ROOT | mutation-pilot-cancel DIR PROFILE PROJECT JOB | read-pilot-open/status/close/reconcile DIR PROFILE_ID | read-pilot-inspect DIR PROFILE_ID JOB_ID | read-pilot-approve DIR PROFILE_ID CONSENT_ID ROOT | read-pilot-cancel DIR PROFILE_ID PROJECT_ID JOB_ID | monitor-history DIR | worker-probe CONCURRENCY | read-file ROOT RELATIVE_PATH | search-files ROOT QUERY RELATIVE_PATH... | profile-status DIR | connect-profile/disconnect-profile/retry-profile DIR PROFILE_ID | run-managed-process DIR PROFILE JOB ROOT | reconcile-managed-process DIR PROFILE JOB | run-process-local DIR PROFILE JOB PROJECT WORKSPACE ACTOR ROOT CWD RUNTIME_MS OUTPUT_BYTES | process-receipt-local DIR PROFILE JOB PROJECT WORKSPACE ACTOR | mutate-file-isolated-local DIR PROFILE JOB PROJECT WORKSPACE ACTOR ROOT (typed JSON stdin, local operator only) | mutate-file-local ROOT (typed JSON stdin, local operator only) | edit-file-local ROOT RELATIVE_PATH new|SHA256 (UTF-8 stdin) | sandbox-status | run-sandbox-local ROOT SHA256_IMAGE SECONDS ENTRYPOINT [ARGS...] | run-developer-local ROOT SHA256_IMAGE SECONDS ENTRYPOINT [ARGS...] (interactive local approval only) | run-managed-mutation DIR PROFILE_ID JOB_ID ROOT (interactive local loopback pilot) | reconcile-managed-mutation DIR PROFILE_ID JOB_ID | run-read-intent[-isolated] DIR PROFILE_ID JOB_ID ROOT | retry-read-receipt DIR PROFILE_ID JOB_ID | reconcile-read-receipts DIR PROFILE_ID | tls-csr/tls-status DIR PROFILE_ID | tls-import DIR PROFILE_ID GENERATION CERT_DER | tls-activate DIR PROFILE_ID GENERATION FINGERPRINT | tls-pin-proof DIR PROFILE_ID GENERATION ORGANIZATION_ID | tls-rotation-proof DIR PROFILE_ID GENERATION ORGANIZATION_ID OLD_FINGERPRINT | tls-discard DIR PROFILE_ID GENERATION | tls-configure-managed DIR PROFILE_ID ORG_ID ISSUER_ORIGIN | tls-prepare-managed/tls-expiry DIR PROFILE_ID | tls-prepare-recovery DIR PROFILE_ID EXPECTED_SERVER_FINGERPRINT_OR_none"
            );
            return Err(Error::Invalid);
        }
    }
    Ok(())
}

async fn browser_enrollment(root: &Path, id: Uuid, cancel: bool) -> Result<()> {
    use roxi_agent::profiles::enrollment::Step;
    use std::time::Duration;
    println!("Local profile: {id}");
    let mut shown = false;
    let work = async {
        loop {
            let delay = match roxi_agent::daemon::enrollment::local_step(root, id, cancel).await? {
                Step::Running => 1,
                Step::Progress => 0,
                Step::Retryable => {
                    eprintln!("Transport unavailable or rate limited; retrying same enrollment.");
                    6
                }
                Step::AwaitingApproval {
                    authorization_url,
                    fingerprint,
                    csr_digest,
                    root_sha256,
                } => {
                    if !shown {
                        println!(
                            "Sign in to the web panel, then open:\n{authorization_url}\nFingerprint: {fingerprint}\nCSR SHA-256: {csr_digest}\nRoot CA SHA-256: {root_sha256}\nWaiting for approval. Ctrl+C pauses local waiting."
                        );
                        shown = true;
                    }
                    6
                }
                Step::NeedsCertificateApproval {
                    authorization_url,
                    fingerprint,
                    csr_digest,
                } => {
                    println!(
                        "Issuer authentication was rejected. If the initial approval expired, reapprove the exact CSR in your original account:\n{authorization_url}\nFingerprint: {fingerprint}\nCSR SHA-256: {csr_digest}\nThen run connect-resume again. If approval is still valid, inspect issuer connectivity and CA configuration."
                    );
                    return Err(Error::Authentication);
                }
                Step::Complete { device_id } => {
                    println!("Device {device_id} enrolled and certificate installed. Enable the profile explicitly.");
                    return Ok(());
                }
                Step::Cancelled => {
                    println!("Enrollment cancelled.");
                    return Ok(());
                }
            };
            tokio::time::sleep(Duration::from_secs(delay)).await;
        }
    };
    let result = tokio::select! {
        value=tokio::time::timeout(Duration::from_secs(540),work)=>value.unwrap_or(Err(Error::Transport)),
        _=tokio::signal::ctrl_c()=>Err(Error::Transport),
    };
    if result.is_err() {
        eprintln!(
            "Enrollment paused or rejected. Resume the same profile with connect-resume DIR {id}; cancel unclaimed offers with connect-cancel DIR {id}."
        );
    }
    result
}

#[cfg(target_os = "linux")]
async fn read_pilot_request(root: &Path, request: roxi_agent::daemon::read_pilot::Request) -> Result<()> {
    use roxi_agent::daemon::control;
    let reply = control::request(root, &control::Request::ReadPilot { request }).await?;
    println!("{}", serde_json::to_string_pretty(&reply).map_err(|_| Error::Invalid)?);
    if !reply.ok {
        return Err(Error::Authentication);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
async fn process_pilot_request(root: &Path, request: roxi_agent::daemon::process_pilot::Request) -> Result<()> {
    use roxi_agent::daemon::control;
    let reply = control::request(root, &control::Request::ProcessPilot { request }).await?;
    println!("{}", serde_json::to_string_pretty(&reply).map_err(|_| Error::Invalid)?);
    if !reply.ok {
        return Err(Error::Conflict);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
async fn mutation_pilot_request(root: &Path, request: roxi_agent::daemon::mutation_pilot::Request) -> Result<()> {
    use roxi_agent::daemon::control;
    let reply = control::request(root, &control::Request::MutationPilot { request }).await?;
    println!("{}", serde_json::to_string_pretty(&reply).map_err(|_| Error::Invalid)?);
    if reply.ok { Ok(()) } else { Err(Error::Authentication) }
}
