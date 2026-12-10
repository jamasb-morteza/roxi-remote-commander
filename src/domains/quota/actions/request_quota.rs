//! Central request accounting; never derives allowance from host metrics.
use crate::domains::{projects::policies::project, quota::dto::usage::Usage};
use laravel::{
    db::{self, AnyTransaction},
    prelude::*,
};

/// Called only after locking and verifying the workspace grant, before replay
/// lookup or admission. A policy row serializes all projects for one account
/// within one organization, even when no limit has been configured.
pub(crate) async fn lock(tx: &mut AnyTransaction<'_>, org: &str, actor: u64) -> laravel::Result<()> {
    let locked = db::query!(tx, "SELECT roxi_request_quota_lock(CAST({org} AS uuid),{actor})")
        .scalar::<bool>()
        .await?
        .unwrap_or(false);
    laravel::abort_unless(locked, 500)?;
    Ok(())
}

/// Use one database clock instant for both the window decision and accepted
/// intent timestamp; no race at midnight or DST and no client-supplied clock.
pub(crate) async fn snapshot(tx: &mut AnyTransaction<'_>, org: &str, actor: u64) -> laravel::Result<Usage> {
    db::query!(
        tx,
        "SELECT * FROM roxi_request_quota_snapshot(CAST({org} AS uuid),{actor},clock_timestamp())"
    )
    .select_one_as()
    .await?
    .or_abort(500)
}

pub async fn own_usage(actor: u64, org: &str) -> laravel::Result<Usage> {
    project::validate_id(org)?;
    db::query!(
        "SELECT s.* FROM organization_memberships m JOIN users u ON u.id=m.user_id
        CROSS JOIN LATERAL roxi_request_quota_snapshot(m.organization_id,m.user_id,statement_timestamp()) s
        WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND u.email_verified_at IS NOT NULL"
    )
    .select_one_as()
    .await?
    .or_abort(404)
}

/// Trusted deployment CLI only. No user-controlled web mutation or automatic
/// allowance. Changing the window applies to existing accepted ledger entries.
pub async fn configure(org: &str, actor: u64, limit: Option<i64>, window: &str) -> laravel::Result<()> {
    project::validate_id(org)?;
    laravel::abort_unless(
        matches!(window, "day" | "week" | "month") && limit.is_none_or(|n| (0..=1_000_000_000).contains(&n)),
        422,
    )?;
    db::transaction(async |tx| {
        db::query!(
            tx,
            "SELECT m.user_id FROM organization_memberships m JOIN users u ON u.id=m.user_id
            WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND u.email_verified_at IS NOT NULL
            FOR SHARE OF m,u"
        )
        .scalar::<i64>()
        .await?
        .or_abort(404)?;
        lock(tx, org, actor).await?;
        db::query!(
            tx,
            "UPDATE request_quota_policies SET request_limit={limit},window_unit={window},updated_at=clock_timestamp()
            WHERE organization_id=CAST({org} AS uuid) AND actor_id={actor}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}
