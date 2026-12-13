use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

pub struct RoxiMcpServiceProvider;

impl ServiceProvider for RoxiMcpServiceProvider {
    fn register(&self, app: &mut Registrar) {
        crate::routes::mcp::register();
        #[cfg(feature = "local-mcp-oauth")]
        if crate::config::alpha_web::production_operations_enabled_in(app.config())
            && crate::mcp::local_oauth::enabled_in(app.config())
        {
            crate::mcp::tools::read_pilot::register_oauth_with_local(true);
        }
        let _ = app;
    }
}
