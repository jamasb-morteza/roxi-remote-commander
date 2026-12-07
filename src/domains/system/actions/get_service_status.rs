use crate::domains::system::dto::service_status::{ServiceStatus, ServiceStatusRequest};

pub fn execute(input: ServiceStatusRequest) -> Result<ServiceStatus, &'static str> {
    if input.format != "summary" {
        return Err("Unsupported status format; use summary.");
    }

    Ok(ServiceStatus {
        service: "roxi-remote-commander",
        version: env!("CARGO_PKG_VERSION"),
        mode: "local-mcp-spike",
        remote_execution_enabled: false,
    })
}
