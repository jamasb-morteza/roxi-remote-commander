//! The token as its holder sees it: `<prefix>_<id>_<secret><checksum>`, built the way GitHub builds its tokens so
//! that secret scanners recognise a leaked one.
//!
//! The prefix says whose token it is; the id finds its row without searching by the secret; the secret is 40 random
//! letters and digits (238 bits); the checksum, CRC32 of everything before it in six base62 characters, lets a
//! scanner tell a token from random text offline. Only the secret is secret.

use crc::{CRC_32_ISO_HDLC, Crc};

/// The secret's length, in letters and digits.
pub(crate) const SECRET_LENGTH: usize = 40;

const CHECKSUM_LENGTH: usize = 6;

/// The longest prefix allowed.
pub(crate) const LONGEST_PREFIX: usize = 16;

const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// CRC-32 as zlib, PNG and GitHub's tokens compute it.
const CRC32: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);

/// The parts of a token a client sent, once its shape and checksum are right.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Presented<'a> {
    pub(crate) id: i64,
    pub(crate) secret: &'a str,
    /// Whether it came with its checksum. One without works only if it was issued without one.
    pub(crate) has_checksum: bool,
}

/// The whole token for the holder.
pub(crate) fn compose(prefix: &str, id: i64, secret: &str) -> String {
    let body = format!("{prefix}_{id}_{secret}");
    let checksum = checksum(&body);

    format!("{body}{checksum}")
}

/// The id and secret of `plain`, when it has the shape of a token and its checksum is right. A token without a
/// checksum, as issued before there was one, counts only when `without_checksum` allows it.
pub(crate) fn parse(plain: &str, without_checksum: WithoutChecksum) -> Option<Presented<'_>> {
    let (prefix, rest) = plain.split_once('_')?;
    let (id, tail) = rest.split_once('_')?;
    if !is_prefix(prefix) || !is_digits(id) || !tail.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    if id.starts_with('0') {
        return None;
    }
    let id = id.parse::<i64>().ok()?;

    let (secret, has_checksum) = match tail.len() {
        length if length == SECRET_LENGTH + CHECKSUM_LENGTH => {
            let (secret, checksum) = tail.split_at(SECRET_LENGTH);
            let body = &plain[..plain.len() - CHECKSUM_LENGTH];
            ((self::checksum(body) == checksum).then_some(secret)?, true)
        }
        SECRET_LENGTH if without_checksum == WithoutChecksum::Accepted => (tail, false),
        _ => return None,
    };

    Some(Presented {
        id,
        secret,
        has_checksum,
    })
}

/// Whether tokens without a checksum are let in, as an application moving its tokens over switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WithoutChecksum {
    Refused,
    Accepted,
}

/// Whether `prefix` may start a token: 1 to 16 lowercase letters and digits.
pub(crate) fn is_prefix(prefix: &str) -> bool {
    (1..=LONGEST_PREFIX).contains(&prefix.len())
        && prefix
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn checksum(body: &str) -> String {
    let mut value = CRC32.checksum(body.as_bytes());
    let mut digits = [b'0'; CHECKSUM_LENGTH];
    for digit in digits.iter_mut().rev() {
        *digit = BASE62[(value % 62) as usize];
        value /= 62;
    }

    digits.iter().map(|&digit| char::from(digit)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "abcdefghijABCDEFGHIJ0123456789abcdefghij";

    #[test]
    fn a_composed_token_parses_back_into_its_id_and_secret() {
        let plain = compose("cm", 42, SECRET);

        assert!(plain.starts_with("cm_42_abcdefghij"));
        assert_eq!(plain.len(), "cm_42_".len() + SECRET_LENGTH + CHECKSUM_LENGTH);
        assert_eq!(
            parse(&plain, WithoutChecksum::Refused),
            Some(Presented {
                id: 42,
                secret: SECRET,
                has_checksum: true
            })
        );
    }

    #[test]
    fn the_checksum_is_crc32_in_base62() {
        // CRC-32 of "123456789" is 0xCBF43926, the check value of the algorithm.
        assert_eq!(CRC32.checksum(b"123456789"), 0xCBF4_3926);
        assert_eq!(checksum("123456789"), "3jZRME");
    }

    #[test]
    fn a_changed_character_breaks_the_checksum() {
        let plain = compose("cm", 42, SECRET);
        let changed = plain.replacen("abc", "abd", 1);
        let other_id = plain.replacen("_42_", "_43_", 1);

        assert_eq!(parse(&changed, WithoutChecksum::Refused), None);
        assert_eq!(parse(&other_id, WithoutChecksum::Refused), None);
    }

    #[test]
    fn a_token_has_one_spelling_of_its_id() {
        for id in ["042", "0"] {
            let body = format!("cm_{id}_{SECRET}");
            let plain = format!("{body}{}", checksum(&body));

            assert_eq!(parse(&plain, WithoutChecksum::Refused), None, "{plain}");
        }
    }

    #[test]
    fn a_token_of_another_prefix_parses_when_its_checksum_is_right() {
        let plain = compose("old", 7, SECRET);

        assert_eq!(parse(&plain, WithoutChecksum::Refused).map(|token| token.id), Some(7));
    }

    #[test]
    fn a_token_without_checksum_parses_only_when_accepted() {
        let plain = format!("cm_42_{SECRET}");

        assert_eq!(parse(&plain, WithoutChecksum::Refused), None);
        assert_eq!(
            parse(&plain, WithoutChecksum::Accepted),
            Some(Presented {
                id: 42,
                secret: SECRET,
                has_checksum: false
            })
        );
    }

    #[test]
    fn misshapen_tokens_dont_parse() {
        let good = compose("cm", 42, SECRET);
        for plain in [
            String::new(),
            "cm".to_owned(),
            "cm_42".to_owned(),
            format!("CM_42_{SECRET}"),
            format!("cm_+42_{SECRET}"),
            format!("cm_0_{SECRET}"),
            format!("cm_-1_{SECRET}"),
            format!("cm_99999999999999999999_{SECRET}"),
            format!("_42_{SECRET}"),
            format!("cm_42_{SECRET}x"),
            format!("{good}x"),
            good.replacen('a', "ä", 1),
            format!("cm_42_{}", &SECRET[..39]),
        ] {
            assert_eq!(parse(&plain, WithoutChecksum::Accepted), None, "{plain}");
        }
    }

    #[test]
    fn prefixes_are_short_lowercase_letters_and_digits() {
        assert!(is_prefix("cm"));
        assert!(is_prefix("lrt2"));
        assert!(!is_prefix(""));
        assert!(!is_prefix("Cm"));
        assert!(!is_prefix("c_m"));
        assert!(!is_prefix(&"a".repeat(LONGEST_PREFIX + 1)));
    }
}
