use laravel::config::Section;

pub(crate) use crate::caller::SHORTEST_TOKEN;

/// The package's configuration, read from the `MCP_*` environment variables.
#[derive(Clone, Section)]
pub struct McpConfig {
    /// The token a client must present to use the HTTP endpoint: at least 32 random characters.
    /// Without one, or with a shorter one, there is no HTTP endpoint, only `mcp:serve`.
    #[env("MCP_TOKEN")]
    pub token: Option<String>,
    /// More tokens, each with a name and what its owner may do, separated by commas:
    /// `ci=<token>:orders.read reports.*, support=<token>:customers.*`. A token without
    /// abilities only reaches tools that need none.
    #[env("MCP_TOKENS")]
    pub tokens: Option<String>,
    /// The addresses and networks that may use the HTTP endpoint, separated by commas, such as
    /// `203.0.113.7, 10.0.0.0/8`. Unset, the token alone decides.
    #[env("MCP_ALLOW")]
    pub allow: Option<String>,
    /// Whether there is an HTTP endpoint. Unset, there is one as soon as a token or an
    /// authorization server is configured. Turn it on yourself when only your own function,
    /// given to `mcp::authenticate_with`, knows the tokens.
    #[env("MCP_HTTP")]
    pub http: Option<bool>,
    /// The HTTP endpoint's path, under the API prefix: `/mcp` is `/api/mcp`.
    #[env("MCP_PATH", default = "/mcp".to_owned())]
    pub path: String,
    /// Whether tools that change something are offered. Off, agents can only read.
    #[env("MCP_ALLOW_WRITES", default = false)]
    pub allow_writes: bool,
    /// What the server is for and how to use it, in a few sentences. Clients hand it to the
    /// model when they connect.
    #[env("MCP_INSTRUCTIONS")]
    pub instructions: Option<String>,
    /// How many tools, prompts, or resources one page of a list holds.
    #[env("MCP_PAGE_SIZE", default = 100)]
    pub page_size: usize,
    /// How many tools one caller may call a minute, over all tools. `0` sets no limit.
    #[env("MCP_CALLS_PER_MINUTE", default = 0)]
    pub calls_per_minute: u32,
    /// The origins of web pages that may call the HTTP endpoint from a browser, separated by
    /// commas, such as `https://claude.ai`. The application's own origin always may.
    #[env("MCP_ORIGINS")]
    pub origins: Option<String>,
    /// The OAuth authorization servers whose access tokens the endpoint takes, separated by
    /// commas, such as `https://auth.example.com`. Set, the endpoint tells clients where to
    /// get a token, and the function given to `mcp::authenticate_with` checks the tokens.
    #[env("MCP_AUTHORIZATION_SERVERS")]
    pub authorization_servers: Option<String>,
    /// The scopes a client can ask the authorization server for, separated by spaces.
    #[env("MCP_SCOPES")]
    pub scopes: Option<String>,
    /// How many seconds a tool, prompt, or resource may take before it is stopped.
    #[env("MCP_TIMEOUT_SECONDS", default = 60)]
    pub timeout_seconds: u64,
    /// How many bytes one answer may hold. A larger one is replaced by a message that tells
    /// the agent to ask for less.
    #[env("MCP_LARGEST_ANSWER", default = 1_048_576)]
    pub largest_answer: usize,
}

/// The configuration holds secrets, so its debug form names none of its values.
impl std::fmt::Debug for McpConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("McpConfig").finish_non_exhaustive()
    }
}
