pub fn register() {
    use crate::mcp::tools::project_context;
    ::mcp::register(project_context::list());
    ::mcp::register(project_context::context());
    ::mcp::register(project_context::machines());
    ::mcp::endpoint(
        ::mcp::Endpoint::new("projects")
            .only(["list_projects", "get_project_context", "list_project_machines"])
            .requires("projects.read")
            .instructions("Project discovery only. Isolated identity fixture; no production remote operations."),
    );
}
