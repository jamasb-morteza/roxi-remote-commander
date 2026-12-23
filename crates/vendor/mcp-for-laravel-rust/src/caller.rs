//! Who is calling: a token's owner, or the developer at the terminal.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

/// Who is calling the server, and what they may do.
///
/// ```
/// use mcp::Caller;
///
/// let support = Caller::new("support").allow(["orders.read", "customers.*"]);
///
/// assert!(support.can("orders.read"));
/// assert!(support.can("customers.update"));
/// assert!(!support.can("orders.refund"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    name: String,
    abilities: Vec<String>,
}

impl Caller {
    /// A caller by name, who may do nothing yet. The name is what logs and limits know the
    /// caller by: a person's ID, a team, or what a token is for.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            abilities: Vec::new(),
        }
    }

    /// A caller who may do everything, such as the developer at the terminal.
    pub fn trusted(name: impl Into<String>) -> Self {
        Self::new(name).allow(["*"])
    }

    /// Lets the caller do these things. An ability that ends in `.*`, such as `orders.*`,
    /// covers everything that starts with `orders.`; `*` covers everything.
    #[must_use]
    pub fn allow<A: Into<String>>(mut self, abilities: impl IntoIterator<Item = A>) -> Self {
        self.abilities.extend(abilities.into_iter().map(Into::into));
        self
    }

    /// The caller's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the caller may do something.
    pub fn can(&self, ability: &str) -> bool {
        self.abilities
            .iter()
            .any(|allowed| match allowed.strip_suffix('*') {
                None => allowed == ability,
                Some("") => true,
                Some(prefix) => prefix.ends_with('.') && ability.starts_with(prefix),
            })
    }

    /// The caller's abilities, as they were given.
    pub fn abilities(&self) -> &[String] {
        &self.abilities
    }
}

type Verified = Pin<Box<dyn Future<Output = Option<Caller>> + Send>>;
type Verifier = Arc<dyn Fn(String) -> Verified + Send + Sync>;

static VERIFIER: RwLock<Option<Verifier>> = RwLock::new(None);

/// Decides who a bearer token belongs to, for tokens that aren't in `MCP_TOKEN` or
/// `MCP_TOKENS`: tokens of your own users, or access tokens of an OAuth authorization server.
///
/// ```no_run
/// use mcp::Caller;
///
/// mcp::authenticate_with(|token| async move {
///     // Look the token up, or check its signature, audience, and expiry.
///     let user_id = "7";
///
///     (token == "a-token-of-user-7").then(|| Caller::new(user_id).allow(["orders.read"]))
/// });
/// ```
///
/// Return `None` for a token you don't know. With an OAuth access token, checking that it was
/// issued for this server (its audience) is this function's job.
pub fn authenticate_with<F, Fut>(verifier: F)
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Option<Caller>> + Send + 'static,
{
    let verifier: Verifier = Arc::new(move |token| Box::pin(verifier(token)));

    *VERIFIER
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(verifier);
}

/// The shortest token that is taken for one. Anything shorter can be guessed.
pub(crate) const SHORTEST_TOKEN: usize = 32;

/// The callers the configuration names: `MCP_TOKEN`'s, who may do everything, and those of
/// `MCP_TOKENS`, written as `name=token:ability ability, name=token`.
pub(crate) fn configured(token: Option<&str>, tokens: Option<&str>) -> Vec<(String, Caller)> {
    let mut callers = Vec::new();
    if let Some(token) = token
        .map(str::trim)
        .filter(|token| token.len() >= SHORTEST_TOKEN)
    {
        callers.push((token.to_owned(), Caller::trusted("token")));
    }

    for entry in tokens.unwrap_or_default().split(',') {
        let Some((name, rest)) = entry.trim().split_once('=') else {
            continue;
        };
        let (token, abilities) = rest.split_once(':').unwrap_or((rest, ""));
        let (name, token) = (name.trim(), token.trim());
        if name.is_empty() || token.len() < SHORTEST_TOKEN {
            if !entry.trim().is_empty() {
                tracing::warn!(
                    target: "mcp",
                    name,
                    "A token of MCP_TOKENS is shorter than {SHORTEST_TOKEN} characters, or has no name. It opens nothing."
                );
            }
            continue;
        }
        callers.push((
            token.to_owned(),
            Caller::new(name).allow(abilities.split_whitespace()),
        ));
    }

    callers
}

/// Who a presented token belongs to: a configured caller, or whoever the application's own
/// function says.
pub(crate) async fn of(presented: &str, configured: &[(String, Caller)]) -> Option<Caller> {
    // Every configured token is compared, so that the time it takes tells nothing about which
    // one matched, or how far.
    let mut found = None;
    for (token, caller) in configured {
        if same(token, presented) {
            found = Some(caller.clone());
        }
    }
    if found.is_some() {
        return found;
    }

    let verifier = VERIFIER
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()?;

    verifier(presented.to_owned()).await
}

/// Compares without telling, by how long it takes, where the tokens differ.
fn same(expected: &str, presented: &str) -> bool {
    expected.len() == presented.len()
        && expected
            .bytes()
            .zip(presented.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";

    #[test]
    fn abilities_cover_what_starts_with_them() {
        let caller = Caller::new("support").allow(["orders.read", "customers.*"]);

        assert!(caller.can("orders.read"));
        assert!(!caller.can("orders.read.all"));
        assert!(caller.can("customers.update"));
        assert!(!caller.can("customersupport.read"));
        assert!(!caller.can("anything"));
        assert!(Caller::trusted("developer").can("anything.at.all"));
        assert!(!Caller::new("nobody").can("orders.read"));
        // A star that isn't a whole segment covers nothing.
        assert!(!Caller::new("odd").allow(["orders*"]).can("orders.read"));
    }

    #[test]
    fn the_configuration_names_callers() {
        let tokens =
            format!("ci={OTHER}:orders.read reports.*, short=abc:orders.read, =noname, nonsense");
        let callers = configured(Some(LONG), Some(&tokens));

        assert_eq!(callers.len(), 2);
        assert_eq!(callers[0].1, Caller::trusted("token"));
        assert_eq!(callers[1].0, OTHER);
        assert_eq!(callers[1].1.name(), "ci");
        assert!(callers[1].1.can("reports.export"));
        assert!(!callers[1].1.can("orders.delete"));
        assert!(configured(Some("short"), None).is_empty());
        assert!(configured(None, None).is_empty());
    }

    #[tokio::test]
    async fn a_token_belongs_to_its_caller_and_to_nobody_else() {
        let callers = configured(Some(LONG), Some(&format!("ci={OTHER}:orders.read")));

        assert_eq!(
            of(LONG, &callers)
                .await
                .map(|caller| caller.name().to_owned())
                .as_deref(),
            Some("token")
        );
        assert_eq!(
            of(OTHER, &callers)
                .await
                .map(|caller| caller.name().to_owned())
                .as_deref(),
            Some("ci")
        );
        assert!(
            of("0123456789abcdef0123456789abcdeX", &callers)
                .await
                .is_none()
        );
        assert!(of("", &callers).await.is_none());
    }
}
