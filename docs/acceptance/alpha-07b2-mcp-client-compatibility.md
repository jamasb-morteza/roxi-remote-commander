# ALPHA-07B.2a — MCP OAuth compatibility and independent HTTPS client

Status: implementation and scoped independent-client acceptance complete (2026-12-10, joolio-dev). ALPHA-07B.2 external deployment and eligible AI chat acceptance remain open.

## Compatibility implementation

Keep pinned mcp-for-laravel-rust 2.0.0, its provider, registry, server, transport, permission filtering and native Reply API. No vendored fork or second JSON-RPC stack. Current OpenAI auth examples place per-tool securitySchemes under _meta; the package already supports Tool::meta and Reply::with_meta. Each of the eight registered project pilot tools advertises OAuth2 with the endpoint projects.read scope and its exact required tool scope. The isolated HTTP middleware mirrors the descriptor to the top-level securitySchemes for JSON tools/list clients that expect it; native SSE retains _meta. It bounds JSON response buffering to 2 MiB and does not change call authorization or tool results. The actual package remains responsible for protocol and transport.

Transport rejects absent/invalid bearer tokens with the package's HTTP 401 WWW-Authenticate. If the admitted token/binding becomes invalid before the domain action, the native error Reply carries _meta["mcp/www_authenticate"] with error, error_description, canonical resource_metadata URL and relevant scopes. This path is tested with a deliberately expired already-admitted caller. Missing tool scope continues to hide the tool and prevent its invocation at the package layer, rather than disclosing unauthorized tool availability or prompting repeatedly for a local grant. No anonymous discovery or execution and no reauthorization prompt for ordinary domain authorization denial. Actual ChatGPT linking UI behavior remains unverified.

## Resource boundary

The prior package has a default all-tools /api/mcp endpoint alongside /api/mcp/projects. A token intended only for the project resource must not be accepted at another resource. When the explicit isolated OAuth mode is selected, the application middleware rejects alternate package endpoint paths (including alternate configured MCP_PATH), noncanonical origin/host and incomplete configuration. It requires the exact HTTPS resource from APP_URL, nonempty valid issuer, empty static master/named tokens and isolated testing environment. Both RFC 9728 root and resource-specific metadata URLs advertise the same exact projects resource; unrelated resource metadata is rejected. No credential/tenant data in metadata. JSON responses use no-store. Existing normal application hard overrides MCP_HTTP and MCP_ALLOW_WRITES off; this is not a production enablement change.

## Independent client acceptance
Final guarded PostgreSQL regression with the SDK explicitly enabled: 35 passed, 0 failed, 2 explicit real-provider tests ignored (10 Device Connections, 6 Device Protocol, 10 Project/Workspace, 5 Native Workers, 1 MCP diagnostics, 2 HTTP feasibility, 1 expanded OAuth integration with actual SDK). Rust check/format, Node syntax, shell syntax and whitespace checks passed. Existing Rustls ring provider deprecation warning remains; no TLS verification was disabled.


The test helper serves the actual Laravel Axum router (not a recreated MCP handler or in-process Test Client) on an ephemeral 127.0.0.1 HTTPS listener using Rustls TLS 1.3. It rejects wrong Host and strips forwarded headers at the fixture TLS boundary. The independent Node process uses the official @modelcontextprotocol/sdk 1.32.2 package installed locally, with the disposable trust anchor via NODE_EXTRA_CA_CERTS (no disabled verification). The SDK obtains RFC 9728 and authorization server metadata from the actual network, generates an authorization URL with PKCE S256 and exact resource, initializes Streamable HTTP, lists eight tools with full scope and five with restricted scope, discovers the authorized project, submits a routed pending read intent, replays the same request ID, polls the status with the restricted token, rejects unauthorized cancel, cancels using the full token, and verifies raw JSON top-level/mirrored securitySchemes and wrong endpoint rejection. Durable database quota is checked to have increased exactly once. This test uses a controlled HTTPS introspection/authorization metadata fixture and test credentials, not a provider-issued token. It is an actual separate process and network transport, but no external internet connection or actual AI chat UI. Actual remote file execution is separately evidenced by ALPHA-07A; this test deliberately stops at pending intent/cancel.

Reproduce with Node and an installed SDK 1.32.2 package directory (for example install into a private QA-only npm prefix, --ignore-scripts, exact version). The SDK is test-only and not a server/worker dependency:

    export ROXI_QA_MCP_SDK_DIR=/absolute/path/to/node_modules/@modelcontextprotocol/sdk
    bash scripts/test.sh --test mcp_oauth -- --nocapture

The same network helper is wired into the existing real-provider acceptance harness:

    bash deploy/scripts/test-mcp-oauth-provider.sh

With ROXI_QA_MCP_SDK_DIR set, the disposable Keycloak realm receives the actual loopback resource audience and the real pre-registered public client; the SDK uses actual provider-issued full/restricted tokens from the existing real PKCE driver. Without it, the previous in-process real-provider acceptance remains available. The combined provider+SDK attempt in this milestone did not execute: downloading the pinned official Keycloak archive timed out after 150 seconds (102,312,887 of 173,550,645 bytes). Prior real provider acceptance from ALPHA-07B.1 remains evidence, not a new successful combined run. The temporary directory was cleaned. No changes to public ingress or identity services.

## Remaining ALPHA-07B.2b

- Run the combined real-provider and independent SDK acceptance (including actual provider logout) on a fresh isolated fixture.
- Decide production authorization provider and account binding administration. Review pre-registered client configuration, exact redirects, client identification and resource binding; DCR/CIMD remain unimplemented/unverified. No dynamic registration is needed for the pre-registered QA client.
- Verify actual eligible AI chat connection, linking UI and tool calls through reviewed gated public HTTPS or supported secure tunnel, then complete applicable ALPHA-06B.3/10 runtime/security/deployment readiness. No production migration/role rollout or activation yet.

Sources reviewed 2026-12-10: https://developers.openai.com/plugins/build/auth (current SDK examples use _meta.securitySchemes and tool-level mcp/www_authenticate); https://help.openai.com/en/articles/12584461-connecting-custom-mcp-servers-in-chatgpt ; https://docs.rs/crate/mcp-for-laravel-rust/2.0.0 . ChatGPT account eligibility must be verified by the user/workspace; this implementation does not guarantee direct private app installation or support on a particular plan.
