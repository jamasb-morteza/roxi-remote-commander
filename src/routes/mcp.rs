pub fn register() {
    crate::mcp::servers::diagnostics::register();
    crate::mcp::servers::projects::register();
}
