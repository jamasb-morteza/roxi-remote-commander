use app::{
    domains::projects::{
        actions::{create_workspace, manage_binding, manage_grant, manage_machine},
        dto::context::MachineContextInput,
    },
    models::User,
};
use laravel::db;

pub async fn workspace(owner: &User, org: &str, project: &str) -> laravel::Result<String> {
    let actor = owner.id;
    let key = "d7".repeat(32);
    let installation=db::query!("INSERT INTO agent_installations(organization_id,reported_installation_id) VALUES(CAST({org} AS uuid),gen_random_uuid()) RETURNING id::text").scalar::<String>().await?.unwrap();
    let profile=db::query!("INSERT INTO agent_profiles(organization_id,installation_id,user_id,display_name) VALUES(CAST({org} AS uuid),CAST({installation} AS uuid),{actor},'OAuth admission fixture') RETURNING id::text").scalar::<String>().await?.unwrap();
    let device=db::query!("INSERT INTO devices(organization_id,display_name,public_key,public_key_fingerprint,profile_id,connection_generation)
        VALUES(CAST({org} AS uuid),'OAuth fixture device',{key},{key},CAST({profile} AS uuid),1) RETURNING id::text").scalar::<String>().await?.unwrap();
    let credential=db::query!("INSERT INTO device_credentials(organization_id,device_id,token_digest,expires_at) VALUES(CAST({org} AS uuid),CAST({device} AS uuid),{key},clock_timestamp()+interval '10 minutes') RETURNING id::text").scalar::<String>().await?.unwrap();
    db::query!("INSERT INTO device_sessions(organization_id,device_id,credential_id,generation) VALUES(CAST({org} AS uuid),CAST({device} AS uuid),CAST({credential} AS uuid),1)").insert().await?;
    let workspace = create_workspace::execute(actor, org, project, "Source").await?;
    let binding = manage_binding::create(actor, org, project, &workspace, &device, "/tmp/roxi-oauth-fixture").await?;
    manage_grant::set(actor, org, project, &binding, &actor.to_string(), "read").await?;
    manage_machine::set(
        actor,
        org,
        project,
        MachineContextInput {
            device_id: device,
            alias: "dev".into(),
            machine_role: "development".into(),
            environment: "testing".into(),
            description: None,
        },
    )
    .await?;
    Ok(workspace)
}
