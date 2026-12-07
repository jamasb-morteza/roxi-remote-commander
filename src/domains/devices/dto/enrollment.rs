/// No Debug/Serialize on one-time secrets. A future adapter must send them only over TLS.
pub struct BeginEnrollment {
    pub display_name: String,
    pub public_key: String,
}
pub struct EnrollmentGrant {
    pub enrollment_id: String,
    pub code: String,
    pub claim_secret: String,
    pub fingerprint: String,
}
pub struct ApproveEnrollment {
    pub organization_id: String,
    pub code: String,
    pub fingerprint: String,
}
pub struct ClaimEnrollment {
    pub enrollment_id: String,
    pub claim_secret: String,
    pub signature: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct PairingConfirmation {
    #[validate(required, max_length(24))]
    pub code: String,
    #[validate(required, max_length(64))]
    pub fingerprint: String,
}
