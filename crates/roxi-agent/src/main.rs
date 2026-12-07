use roxi_agent::{Error, Result, journal::Journal, profiles::Store, resources};
use std::path::Path;
use uuid::Uuid;
#[tokio::main(worker_threads = 2)]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
async fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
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
        [cmd, dir] if cmd == "daemon" => roxi_agent::daemon::run(Path::new(dir)).await?,
        [cmd, dir] if cmd == "monitor-history" => {
            let entries = roxi_agent::daemon::history(Path::new(dir), 0, 1000).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&entries).map_err(|_| Error::Invalid)?
            );
        }
        [cmd] if cmd == "diagnostic-child" => roxi_agent::process::child().await?,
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
        [cmd, dir, id, job, root] if cmd == "run-read-intent" => {
            use roxi_agent::jobs::read::PreparedRead;
            let s = Store::open(Path::new(dir))?;
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid)?;
            let job = Uuid::parse_str(job).map_err(|_| Error::Invalid)?;
            let p = s.load(id)?;
            let b = s.binding(id)?.ok_or(Error::Authentication)?;
            let tls = roxi_agent::connections::tls::profile_tls(&s, id)?;
            let c = roxi_agent::connections::credentials::CredentialClient::new(&p.origin, (*tls).clone())?;
            let access = c.refresh(&s, id).await?;
            let offer = c.read_offer(&s, id, &access, job).await?;
            let prepared = PreparedRead::prepare(id, &b, Path::new(root), offer)?;
            println!(
                "{}\nApprove this exact read/search request? Type YES.",
                serde_json::to_string_pretty(prepared.offer()).map_err(|_| Error::Invalid)?
            );
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "YES" {
                return Err(Error::Authentication);
            }
            let journal = Journal::open(&s.profile_dir(id), id).await?;
            journal.recover_after_process_restart().await?;
            let lease = c.claim_read(&s, id, &access, prepared.offer()).await?;
            let receipt = prepared.execute(&journal, &lease).await?;
            let ack = c
                .complete_read(&s, id, &access, job, lease.dispatch_id, &receipt)
                .await?;
            println!("{}", serde_json::to_string_pretty(&ack).map_err(|_| Error::Invalid)?);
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
            let receipt = journal
                .receipt_bound(offer.identity(), &offer.local_digest(lease))
                .await?
                .ok_or(Error::Conflict)?;
            let receipt = roxi_agent::jobs::read::wire(&receipt)?;
            let ack = c.complete_read(&s, id, &access, job, lease, &receipt).await?;
            println!("{}", serde_json::to_string_pretty(&ack).map_err(|_| Error::Invalid)?);
        }
        _ => {
            eprintln!(
                "Usage: roxi-agent --version | init DIR | add-profile DIR HTTPS_ORIGIN LABEL | list DIR | capabilities | sample DIR | record-sample DIR PROFILE_ID | history DIR PROFILE_ID | limits | watch DIR PROFILE_ID COUNT | trust-ca DIR PROFILE_ID CA_DER | pair DIR PROFILE_ID | enable/disable DIR PROFILE_ID | daemon DIR | monitor-history DIR | worker-probe CONCURRENCY | read-file ROOT RELATIVE_PATH | search-files ROOT QUERY RELATIVE_PATH... | profile-status DIR | connect-profile/disconnect-profile/retry-profile DIR PROFILE_ID | edit-file-local ROOT RELATIVE_PATH new|SHA256 (UTF-8 stdin) | run-sandbox-local ROOT SHA256_IMAGE SECONDS ENTRYPOINT [ARGS...] | run-read-intent DIR PROFILE_ID JOB_ID ROOT | retry-read-receipt DIR PROFILE_ID JOB_ID"
            );
            return Err(Error::Invalid);
        }
    }
    Ok(())
}
