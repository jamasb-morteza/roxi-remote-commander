use crate::domains::system::{actions::get_service_status, dto::service_status::ServiceStatusRequest};
use serde_json::json;

pub fn tool() -> ::mcp::Tool {
    ::mcp::Tool::new(
        "service_status",
        "Returns static service version and execution availability.",
    )
    .choice("format", "Response format", &["summary"])
    .requires("diagnostics.read")
    .idempotent()
    .closed_world()
    .output(json!({
        "type": "object",
        "properties": {
            "service": {"type": "string"}, "version": {"type": "string"},
            "mode": {"type": "string"}, "remote_execution_enabled": {"type": "boolean"}
        },
        "required": ["service", "version", "mode", "remote_execution_enabled"],
        "additionalProperties": false
    }))
    .handle_with(|input: ServiceStatusRequest| async move {
        let status = get_service_status::execute(input).map_err(str::to_owned)?;
        serde_json::to_value(status).map_err(|error| error.to_string())
    })
}
