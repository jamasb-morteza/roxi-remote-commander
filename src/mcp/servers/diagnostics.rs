pub fn register() {
    ::mcp::register(crate::mcp::tools::service_status::tool());
    ::mcp::endpoint(
        ::mcp::Endpoint::new("diagnostics")
            .only(["service_status"])
            .requires("diagnostics.read")
            .instructions("Read-only development diagnostics. No device or command execution."),
    );
}
