use laravel::config::Section;

#[derive(Clone, Section)]
pub struct McpOAuth {
    #[env("ROXI_MCP_OAUTH_TEST_ENABLED", default = false)]
    pub test_enabled: bool,
    #[env("ROXI_MCP_LOCAL_OAUTH_TEST_ENABLED", default = false)]
    pub local_test_enabled: bool,
    #[env("ROXI_MCP_OAUTH_ISSUER")]
    pub issuer: Option<String>,
    #[env("ROXI_MCP_OAUTH_RESOURCE")]
    pub resource: Option<String>,
    #[env("ROXI_MCP_OAUTH_INTROSPECTION_URL")]
    pub introspection_url: Option<String>,
    #[env("ROXI_MCP_OAUTH_INTROSPECTION_CLIENT")]
    pub introspection_client: Option<String>,
    #[env("ROXI_MCP_OAUTH_INTROSPECTION_SECRET")]
    pub introspection_secret: Option<String>,
    #[env("ROXI_MCP_OAUTH_ALLOWED_CLIENT")]
    pub allowed_client: Option<String>,
    #[env("ROXI_MCP_OAUTH_TEST_CA_PEM")]
    pub test_ca_pem: Option<String>,
}
impl std::fmt::Debug for McpOAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpOAuth").finish_non_exhaustive()
    }
}
