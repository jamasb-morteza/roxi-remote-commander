//! The state a client carries back when the user was asked something.
//!
//! The server keeps nothing between a question and its answer: the client retries the call and
//! hands back a small text the server gave it. A client can change that text, so it is signed,
//! bound to the caller and to the very call it was made for, and only good for a few minutes.

use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};

/// How long a question waits for its answer.
const GOOD_FOR_SECONDS: u64 = 15 * 60;

/// The key states are signed with: the application's key, or, without one, a key that lasts as
/// long as the process.
static KEY: LazyLock<Vec<u8>> = LazyLock::new(|| {
    laravel::context::Context::current()
        .and_then(|_| laravel::config::config().app.key.clone())
        .map(String::into_bytes)
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| laravel::str::random(48).into_bytes())
});

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The state for a call: who made it, what it was, and until when the answer counts.
pub(crate) fn issue(caller: &str, method: &str, name: &str, arguments: &Value) -> String {
    let expires = now() + GOOD_FOR_SECONDS;
    let signature = signed(expires, caller, method, name, arguments);

    format!("{expires}.{signature}")
}

/// Whether a state is one this server issued for exactly this call by this caller, and still good.
pub(crate) fn verify(
    state: &str,
    caller: &str,
    method: &str,
    name: &str,
    arguments: &Value,
) -> bool {
    let Some((expires, signature)) = state.split_once('.') else {
        return false;
    };
    let Ok(expires) = expires.parse::<u64>() else {
        return false;
    };
    let expected = signed(expires, caller, method, name, arguments);

    expires >= now()
        && expected.len() == signature.len()
        && expected
            .bytes()
            .zip(signature.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

fn signed(expires: u64, caller: &str, method: &str, name: &str, arguments: &Value) -> String {
    let mut message = Vec::new();
    for part in [expires.to_string().as_str(), caller, method, name] {
        message.extend_from_slice(part.as_bytes());
        message.push(0);
    }
    canonical(arguments, &mut message);

    hex(&hmac(&KEY, &message))
}

/// A value's JSON with the keys of every object in order, so that two clients that write the
/// same arguments in another order mean the same call.
fn canonical(value: &Value, into: &mut Vec<u8>) {
    match value {
        Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            into.push(b'{');
            for key in keys {
                into.extend_from_slice(Value::String(key.clone()).to_string().as_bytes());
                into.push(b':');
                canonical(&fields[key], into);
                into.push(b',');
            }
            into.push(b'}');
        }
        Value::Array(items) => {
            into.push(b'[');
            for item in items {
                canonical(item, into);
                into.push(b',');
            }
            into.push(b']');
        }
        other => into.extend_from_slice(other.to_string().as_bytes()),
    }
}

/// HMAC-SHA256, as RFC 2104 defines it.
fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0_u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }

    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());

    outer.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn hmac_matches_the_test_vectors_of_rfc_4231() {
        assert_eq!(
            hex(&hmac(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // A key longer than a block is hashed first.
        assert_eq!(
            hex(&hmac(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn a_state_is_only_good_for_its_own_call() {
        let arguments = json!({ "order": 7, "lines": [1, 2], "note": { "b": 1, "a": 2 } });
        let reordered = json!({ "note": { "a": 2, "b": 1 }, "lines": [1, 2], "order": 7 });
        let state = issue("anna", "tools/call", "orders_refund", &arguments);

        assert!(verify(
            &state,
            "anna",
            "tools/call",
            "orders_refund",
            &arguments
        ));
        assert!(verify(
            &state,
            "anna",
            "tools/call",
            "orders_refund",
            &reordered
        ));
        assert!(!verify(
            &state,
            "ben",
            "tools/call",
            "orders_refund",
            &arguments
        ));
        assert!(!verify(
            &state,
            "anna",
            "tools/call",
            "orders_delete",
            &arguments
        ));
        assert!(!verify(
            &state,
            "anna",
            "prompts/get",
            "orders_refund",
            &arguments
        ));
        assert!(!verify(
            &state,
            "anna",
            "tools/call",
            "orders_refund",
            &json!({ "order": 8 })
        ));
        assert!(!verify(
            &state,
            "anna",
            "tools/call",
            "orders_refund",
            &json!({ "order": 7, "lines": [2, 1], "note": { "a": 2, "b": 1 } })
        ));
    }

    #[test]
    fn a_changed_or_an_old_state_is_refused() {
        let arguments = json!({});
        let state = issue("anna", "tools/call", "x", &arguments);
        let (expires, signature) = state.split_once('.').unwrap();
        let later = format!("{}.{signature}", expires.parse::<u64>().unwrap() + 3600);
        let old = format!("1.{}", signed(1, "anna", "tools/call", "x", &arguments));

        assert!(!verify(&later, "anna", "tools/call", "x", &arguments));
        assert!(!verify(&old, "anna", "tools/call", "x", &arguments));
        for nonsense in ["", "abc", "1.2", ".", "99999999999.zz"] {
            assert!(
                !verify(nonsense, "anna", "tools/call", "x", &arguments),
                "{nonsense}"
            );
        }
    }
}
