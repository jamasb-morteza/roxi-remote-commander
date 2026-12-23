//! The two generations of the protocol, and what differs between them.
//!
//! Up to revision 2025-11-25 a client introduces itself once, with `initialize`, and the
//! connection remembers. Since 2026-07-28 nothing is remembered: every request says which
//! revision it speaks and what its client can do. The server answers both, and tells them
//! apart by how a request is written.

use serde_json::{Value, json};

/// The revision that needs no `initialize`.
pub(crate) const MODERN: &str = "2026-07-28";
/// The revisions that start with `initialize`, newest first.
pub(crate) const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub(crate) const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
pub(crate) const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
pub(crate) const SERVER_KEY: &str = "io.modelcontextprotocol/serverInfo";
pub(crate) const SUBSCRIPTION_KEY: &str = "io.modelcontextprotocol/subscriptionId";

/// The request's parameters are wrong. Also what a missing tool, prompt, or resource is.
pub(crate) const INVALID_PARAMS: i64 = -32602;
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;
pub(crate) const INTERNAL: i64 = -32603;
/// A header of an HTTP request says something else than its body.
pub(crate) const HEADER_MISMATCH: i64 = -32020;
/// The call needs something the client didn't say it can do.
pub(crate) const MISSING_CAPABILITY: i64 = -32021;
pub(crate) const UNSUPPORTED_VERSION: i64 = -32022;
/// A resource that doesn't exist, as revisions before 2026-07-28 say it.
pub(crate) const LEGACY_RESOURCE_NOT_FOUND: i64 = -32002;

/// Which generation of the protocol a request speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Era {
    /// A client that introduced itself with `initialize`.
    Legacy,
    /// A request that carries its revision and its client's capabilities itself.
    Modern,
}

/// Every revision the server speaks, newest first.
pub(crate) fn supported() -> Vec<&'static str> {
    std::iter::once(MODERN).chain(LEGACY).collect()
}

/// Tells which generation a request speaks, from its parameters. `Err` with the error to
/// answer when it names a revision the server doesn't speak, or leaves out what it must say.
pub(crate) fn era_of(params: &Value) -> Result<Era, (i64, String, Option<Value>)> {
    let meta = &params["_meta"];
    let Some(version) = meta.get(VERSION_KEY) else {
        return Ok(Era::Legacy);
    };

    if version.as_str() != Some(MODERN) {
        return Err((
            UNSUPPORTED_VERSION,
            "Unsupported protocol version".to_owned(),
            Some(json!({ "supported": supported(), "requested": version })),
        ));
    }
    if !meta.get(CAPABILITIES_KEY).is_some_and(Value::is_object) {
        return Err((
            INVALID_PARAMS,
            format!("The request's `_meta` must hold `{CAPABILITIES_KEY}`, an object."),
            None,
        ));
    }

    Ok(Era::Modern)
}

pub(crate) fn success(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub(crate) fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

pub(crate) fn failure_with(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut failure = failure(id, code, message);
    if let Some(data) = data {
        failure["error"]["data"] = data;
    }
    failure
}

/// One page of a list that is sorted by name: the items after the cursor, and the cursor for
/// the page after, when there is one. `Err` for a cursor this server didn't hand out.
pub(crate) fn page(
    items: Vec<(String, Value)>,
    cursor: Option<&str>,
    size: usize,
) -> Result<(Vec<Value>, Option<String>), ()> {
    let after = match cursor {
        None => None,
        Some(cursor) => Some(decoded(cursor).ok_or(())?),
    };
    let mut rest = items
        .into_iter()
        .filter(|(name, _)| after.as_deref().is_none_or(|after| name.as_str() > after));

    let size = size.max(1);
    let page: Vec<(String, Value)> = rest.by_ref().take(size).collect();
    // A cursor names the last item of its page, so a list that changes between two pages
    // neither repeats an item nor skips one that was there all along.
    let next = match (rest.next(), page.last()) {
        (Some(_), Some((last, _))) => Some(crate::reply::base64(last.as_bytes())),
        _ => None,
    };

    Ok((page.into_iter().map(|(_, item)| item).collect(), next))
}

/// Text that was written as base64. `None` when it isn't base64 of text.
pub(crate) fn decoded(encoded: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(encoded.len() / 4 * 3);
    let mut group = 0_u32;
    let mut held = 0;

    for character in encoded.trim_end_matches('=').bytes() {
        let six = match character {
            b'A'..=b'Z' => character - b'A',
            b'a'..=b'z' => character - b'a' + 26,
            b'0'..=b'9' => character - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        group = (group << 6) | u32::from(six);
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((group >> held) as u8);
            group &= (1 << held) - 1;
        }
    }

    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<(String, Value)> {
        names
            .iter()
            .map(|name| ((*name).to_owned(), json!(name)))
            .collect()
    }

    #[test]
    fn a_request_says_which_generation_it_speaks() {
        let modern = json!({ "_meta": { VERSION_KEY: MODERN, CAPABILITIES_KEY: {} } });
        let future = json!({ "_meta": { VERSION_KEY: "2099-01-01", CAPABILITIES_KEY: {} } });
        let incomplete = json!({ "_meta": { VERSION_KEY: MODERN } });

        assert_eq!(era_of(&json!({ "name": "x" })), Ok(Era::Legacy));
        assert_eq!(era_of(&json!(null)), Ok(Era::Legacy));
        assert_eq!(era_of(&modern), Ok(Era::Modern));
        let (code, _, data) = era_of(&future).unwrap_err();
        assert_eq!(code, UNSUPPORTED_VERSION);
        assert_eq!(
            data.unwrap(),
            json!({ "supported": supported(), "requested": "2099-01-01" })
        );
        assert_eq!(era_of(&incomplete).unwrap_err().0, INVALID_PARAMS);
    }

    #[test]
    fn a_list_is_handed_out_page_by_page() {
        let all = || items(&["a", "b", "c", "d", "e"]);

        let (first, cursor) = page(all(), None, 2).unwrap();
        let (second, cursor) = page(all(), cursor.as_deref(), 2).unwrap();
        let (third, end) = page(all(), cursor.as_deref(), 2).unwrap();

        assert_eq!(first, [json!("a"), json!("b")]);
        assert_eq!(second, [json!("c"), json!("d")]);
        assert_eq!(third, [json!("e")]);
        assert_eq!(end, None);
        assert_eq!(
            page(all(), None, 5).unwrap().1,
            None,
            "a full last page has no page after it"
        );
        assert!(page(all(), Some("not a cursor!"), 2).is_err());
        assert!(page(Vec::new(), None, 2).unwrap().0.is_empty());
    }

    #[test]
    fn a_list_that_changes_between_pages_repeats_and_skips_nothing() {
        let (_, cursor) = page(items(&["a", "b", "c"]), None, 2).unwrap();
        let (second, _) = page(items(&["a", "aa", "c", "d"]), cursor.as_deref(), 2).unwrap();

        assert_eq!(second, [json!("c"), json!("d")]);
    }

    #[test]
    fn base64_is_read_back() {
        for text in ["", "f", "fo", "foo", "orders_count", "grüezi"] {
            assert_eq!(
                decoded(&crate::reply::base64(text.as_bytes())).as_deref(),
                Some(text)
            );
        }
        assert_eq!(decoded("Zm9v"), Some("foo".to_owned()));
        assert!(decoded("%%%").is_none());
        assert!(decoded("/w==").is_none(), "bytes that aren't text");
    }
}
