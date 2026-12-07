use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

pub struct RoxiMcpServiceProvider;

impl ServiceProvider for RoxiMcpServiceProvider {
    fn register(&self, _app: &mut Registrar) {
        crate::routes::mcp::register();
    }
}
