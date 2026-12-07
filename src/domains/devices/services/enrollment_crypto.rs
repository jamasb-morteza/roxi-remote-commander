use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
    signature::{ED25519, UnparsedPublicKey},
};

pub fn random_hex<const N: usize>() -> laravel::Result<String> {
    let mut bytes = [0u8; N];
    SystemRandom::new().fill(&mut bytes).map_err(|_| laravel::abort(500))?;
    Ok(hex::encode(bytes))
}
pub fn digest_hex(value: &str) -> String {
    hex::encode(digest(&SHA256, value.as_bytes()))
}
pub fn normalize_hex(value: &str, size: usize) -> laravel::Result<String> {
    if value.len() != size * 2 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(laravel::abort(422));
    }
    Ok(value.to_ascii_lowercase())
}
pub fn fingerprint(key: &str) -> laravel::Result<String> {
    let key = normalize_hex(key, 32)?;
    let bytes = hex::decode(key).map_err(|_| laravel::abort(422))?;
    Ok(hex::encode(digest(&SHA256, &bytes)))
}
pub fn proof_message(enrollment_id: &str, claim_secret: &str) -> String {
    format!("roxi-device-enrollment-v1\n{enrollment_id}\n{claim_secret}")
}
pub fn verify(key: &str, signature: &str, message: &str) -> laravel::Result<()> {
    let key = hex::decode(normalize_hex(key, 32)?).map_err(|_| laravel::abort(422))?;
    let signature = hex::decode(normalize_hex(signature, 64)?).map_err(|_| laravel::abort(422))?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(message.as_bytes(), &signature)
        .map_err(|_| laravel::abort(403))
}
