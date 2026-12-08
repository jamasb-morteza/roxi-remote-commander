use laravel::{OrAbort, db, hash::PasswordHash};

/// Operator-only action. Never expose as a web endpoint.
pub enum Account {
    New {
        name: String,
        email: String,
        password: PasswordHash,
    },
    Existing {
        id: u64,
        password: Option<PasswordHash>,
    },
}

pub enum Organization {
    New(String),
    Existing(uuid::Uuid),
}

pub async fn execute(account: Account, organization: Organization) -> laravel::Result<(String, String)> {
    db::transaction(async |tx| {
        let (user_id, verified) = match account {
            Account::New { name, email, password } => {
                let id = db::query!(tx, "INSERT INTO users(name,email,password,email_verified_at,google_invited,created_at,updated_at) VALUES ({name},{email},{password},now(),false,now(),now()) RETURNING id").scalar::<u64>().await?.or_abort(500)?;
                (id, true)
            }
            Account::Existing { id, password } => {
                let verified = db::query!(tx, "SELECT email_verified_at IS NOT NULL FROM users WHERE id={id} FOR UPDATE").scalar::<bool>().await?.or_abort(404)?;
                if !verified {
                    let hash = password.ok_or_else(|| laravel::abort(409))?;
                    db::query!(tx, "UPDATE users SET password={hash},email_verified_at=now(),remember_token=NULL,updated_at=now() WHERE id={id}").update().await?;
                    db::query!(tx, "DELETE FROM sessions WHERE user_id={id}").delete().await?;
                } else {
                    // If verification changed after the prompt, fail rather than replacing credentials.
                    laravel::abort_if(password.is_some(), 409)?;
                }
                (id, true)
            }
        };
        laravel::abort_unless(verified,403)?;
        let (org, role) = match organization {
            Organization::New(name) => {
                let name = name.trim();
                laravel::abort_if(name.is_empty() || name.chars().count()>120,422)?;
                let id = db::query!(tx,"INSERT INTO organizations(name) VALUES ({name}) RETURNING id::text").scalar::<String>().await?.or_abort(500)?;
                (id, "owner")
            }
            Organization::Existing(id) => {
                let id = id.to_string();
                let org = db::query!(tx,"SELECT id::text FROM organizations WHERE id=CAST({id} AS uuid) FOR UPDATE").scalar::<String>().await?.or_abort(404)?;
                (org, "admin")
            }
        };
        let actual = db::query!(tx,"INSERT INTO organization_memberships(organization_id,user_id,role) VALUES (CAST({org} AS uuid),{user_id},{role}) ON CONFLICT(organization_id,user_id) DO UPDATE SET role=CASE WHEN organization_memberships.role='owner' THEN 'owner' ELSE EXCLUDED.role END RETURNING role").scalar::<String>().await?.or_abort(500)?;
        Ok((org, actual))
    }).await
}
