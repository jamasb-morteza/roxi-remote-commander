use laravel::db::{self,AnyTransaction};
pub async fn migrate(tx:&mut AnyTransaction<'_>)->laravel::Result<()>{
 db::query!(tx,"CREATE TABLE device_certificate_approvals(request_id uuid PRIMARY KEY,organization_id uuid NOT NULL,device_id uuid NOT NULL,approved_by bigint NOT NULL REFERENCES users(id),csr_digest char(64) NOT NULL,previous_fingerprint char(64),expires_at timestamptz NOT NULL,consumed_at timestamptz,created_at timestamptz NOT NULL DEFAULT clock_timestamp(),FOREIGN KEY(organization_id,device_id) REFERENCES devices(organization_id,id) ON DELETE CASCADE);
 CREATE TABLE device_certificate_issuances(request_id uuid PRIMARY KEY,organization_id uuid NOT NULL,device_id uuid NOT NULL,csr_digest char(64) NOT NULL,previous_fingerprint char(64),fingerprint char(64) NOT NULL UNIQUE,public_key_digest char(64) NOT NULL UNIQUE,certificate_hex text NOT NULL CHECK(length(certificate_hex) BETWEEN 1 AND 65536),certificate_chain jsonb NOT NULL DEFAULT '[]'::jsonb CHECK(jsonb_typeof(certificate_chain)='array'),not_after bigint NOT NULL,issuance_reason text NOT NULL CHECK(issuance_reason IN ('approved','renewal')),issued_at timestamptz NOT NULL DEFAULT clock_timestamp(),FOREIGN KEY(organization_id,device_id,fingerprint) REFERENCES device_certificate_pins(organization_id,device_id,fingerprint) ON DELETE RESTRICT);
 CREATE INDEX device_certificate_issuances_device_time ON device_certificate_issuances(device_id,issued_at DESC);
 ALTER TABLE device_certificate_pins ADD COLUMN not_after bigint CHECK(not_after>0);
 ALTER TABLE device_auth_challenges ADD COLUMN certificate_fingerprint char(64) REFERENCES device_certificate_pins(fingerprint);
 ALTER TABLE device_credentials ADD COLUMN certificate_fingerprint char(64), ADD CONSTRAINT device_credentials_certificate_scope FOREIGN KEY(organization_id,device_id,certificate_fingerprint) REFERENCES device_certificate_pins(organization_id,device_id,fingerprint);").unprepared().await?;
 Ok(())
}
