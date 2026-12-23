//! More than one server in an application: each with its own address, and its own part of the
//! tools.

use std::collections::BTreeMap;
use std::sync::RwLock;

use laravel::http::Request;

use crate::config::McpConfig;
use crate::server::Server;

/// A server of its own under the application's MCP address, such as one for the support team
/// next to the one for developers.
///
/// ```
/// use mcp::Endpoint;
///
/// mcp::endpoint(
///     Endpoint::new("support")
///         .only(["orders_*", "customers_find"])
///         .requires("support")
///         .instructions("Look up orders and customers. Never share payment details."),
/// );
/// ```
///
/// It answers at `/api/mcp/support`, and from the terminal with `mcp:serve --endpoint support`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    name: String,
    only: Option<Vec<String>>,
    requires: Option<String>,
    instructions: Option<String>,
}

static ENDPOINTS: RwLock<BTreeMap<String, Endpoint>> = RwLock::new(BTreeMap::new());

/// Adds a server of its own. Call it where the application registers its services. An endpoint
/// registered under a name that is taken replaces the earlier one.
pub fn endpoint(endpoint: Endpoint) {
    if crate::registry::accepts("endpoint", &endpoint.name) {
        ENDPOINTS
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(endpoint.name.clone(), endpoint);
    }
}

/// Every added endpoint, by name.
pub fn endpoints() -> Vec<Endpoint> {
    ENDPOINTS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values()
        .cloned()
        .collect()
}

impl Endpoint {
    /// An endpoint by its name, which is the last part of its address: letters, digits, `_`,
    /// `-`, and `.`.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            only: None,
            requires: None,
            instructions: None,
        }
    }

    /// The application's first endpoint, which offers everything.
    pub(crate) fn main() -> Self {
        Self::new("")
    }

    /// Offers only the tools, prompts, and resources whose names fit one of these patterns. A
    /// pattern is a name, or the start of names followed by `*`: `orders_*`.
    #[must_use]
    pub fn only<P: Into<String>>(mut self, patterns: impl IntoIterator<Item = P>) -> Self {
        self.only = Some(patterns.into_iter().map(Into::into).collect());
        self
    }

    /// Answers only callers with an ability. Everybody else is told nothing.
    #[must_use]
    pub fn requires(mut self, ability: &str) -> Self {
        self.requires = Some(ability.to_owned());
        self
    }

    /// Tells agents what this endpoint is for, instead of `MCP_INSTRUCTIONS`.
    #[must_use]
    pub fn instructions(mut self, instructions: &str) -> Self {
        self.instructions = Some(instructions.to_owned());
        self
    }

    /// The endpoint's name. Empty for the application's first endpoint.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The ability a caller needs for the endpoint, when it needs one.
    pub fn required_ability(&self) -> Option<&str> {
        self.requires.as_deref()
    }

    /// The server that answers at this endpoint.
    pub fn server(&self, config: &McpConfig) -> Server {
        let mut server = Server::configured(config);
        if let Some(patterns) = &self.only {
            server = server.only(patterns.clone());
        }
        if let Some(instructions) = &self.instructions {
            server = server.instructions(instructions.clone());
        }
        server
    }
}

/// The first endpoint's path, with the API's prefix: `/api/mcp`.
pub(crate) fn default_path(config: &McpConfig) -> String {
    format!("/api/{}", config.path.trim_matches('/'))
}

/// The endpoint a path leads to: the first one, or one that was added by name.
fn at(path: &str, config: &McpConfig) -> Option<Endpoint> {
    let rest = path
        .trim_end_matches('/')
        .strip_prefix(default_path(config).as_str())?;

    match rest.strip_prefix('/') {
        None if rest.is_empty() => Some(Endpoint::main()),
        Some(name) => ENDPOINTS
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(name)
            .cloned(),
        None => None,
    }
}

/// The endpoint a request asks for.
pub(crate) fn asked_for(request: &Request, config: &McpConfig) -> Option<Endpoint> {
    at(request.path(), config)
}

pub(crate) fn is_served_at(path: &str, config: &McpConfig) -> bool {
    at(path, config).is_some()
}

/// The endpoint of a name: the first one for no name.
pub(crate) fn named(name: Option<&str>) -> Option<Endpoint> {
    match name {
        None | Some("") => Some(Endpoint::main()),
        Some(name) => endpoints()
            .into_iter()
            .find(|endpoint| endpoint.name == name),
    }
}
