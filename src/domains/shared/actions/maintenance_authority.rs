//! Only the disposable restricted Scheduler uses the fixed DB authority.
//! Older/unrestricted deployments keep the existing command contract.
use laravel::db;

pub(crate) enum Task {
    Sessions,
    Credentials,
    Observations,
    GoogleLogins,
    ReadLeases,
}

pub(crate) async fn execute(task: Task) -> laravel::Result<Option<u64>> {
    if laravel::config().app.env.as_str() != "testing"
        || std::env::var("ROXI_QA_RESTRICTED_RUNTIME").as_deref() != Ok("1")
        || std::env::var("ROXI_QA_SERVICE_ROLE").as_deref() != Ok("roxi_qa_scheduler")
    {
        return Ok(None);
    }
    // Never fall back to direct SQL on missing function, wrong role or error.
    let result = match task {
        Task::Sessions => {
            db::query!("SELECT public.roxi_qa_prune_sessions()")
                .scalar::<i64>()
                .await?
        }
        Task::Credentials => {
            db::query!("SELECT public.roxi_qa_prune_credentials()")
                .scalar::<i64>()
                .await?
        }
        Task::Observations => {
            db::query!("SELECT public.roxi_qa_prune_observations()")
                .scalar::<i64>()
                .await?
        }
        Task::GoogleLogins => {
            db::query!("SELECT public.roxi_qa_prune_google_logins()")
                .scalar::<i64>()
                .await?
        }
        Task::ReadLeases => {
            db::query!("SELECT public.roxi_qa_expire_read_leases()")
                .scalar::<i64>()
                .await?
        }
    };
    result
        .and_then(|n| u64::try_from(n).ok())
        .map(Some)
        .ok_or_else(|| laravel::abort(500))
}
