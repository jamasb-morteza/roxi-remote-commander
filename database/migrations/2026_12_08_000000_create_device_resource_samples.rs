use laravel::db::{self,AnyTransaction};
pub async fn migrate(tx:&mut AnyTransaction<'_>)->laravel::Result<()> {
 db::query!(tx,"CREATE TABLE device_resource_samples(organization_id uuid NOT NULL,device_id uuid NOT NULL,sample_id uuid NOT NULL,observed_at_ms bigint NOT NULL CHECK(observed_at_ms>0),payload jsonb NOT NULL CHECK(jsonb_typeof(payload)='object'),received_at timestamptz NOT NULL DEFAULT clock_timestamp(),PRIMARY KEY(device_id,sample_id),FOREIGN KEY(organization_id,device_id) REFERENCES devices(organization_id,id) ON DELETE CASCADE); CREATE INDEX device_resource_samples_latest ON device_resource_samples(device_id,received_at DESC,sample_id DESC);").unprepared().await?;
 Ok(())
}
