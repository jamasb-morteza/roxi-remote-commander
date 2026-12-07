#![cfg(feature = "mcp-for-laravel-rust")]

use serde_json::json;

#[tokio::test]
async fn diagnostics_contract_and_scope() {
    app::routes::mcp::register();
    let allowed = mcp::testing::client().acting_as(mcp::Caller::new("fixture").allow(["diagnostics.read"]));
    let denied = mcp::testing::client().acting_as(mcp::Caller::new("fixture-denied"));
    let answer = allowed.tool("service_status", json!({"format":"summary"})).await;
    answer.assert_ok();
    assert_eq!(answer.structured()["service"], "roxi-remote-commander");
    assert_eq!(answer.structured()["remote_execution_enabled"], false);
    allowed.tool("service_status", json!({})).await.assert_has_errors();
    allowed
        .tool("service_status", json!({"format":"invalid"}))
        .await
        .assert_has_errors();
    denied
        .tool("service_status", json!({"format":"summary"}))
        .await
        .assert_has_errors();
    // Every planned operational tool remains unavailable until verified execution/auth gates.
    for name in [
        "list_devices",
        "who_am_i",
        "shutdown",
        "get_tool_result",
        "list_remote_tool_calls",
        "start_process",
        "read_process_output",
        "interact_with_process",
        "force_terminate",
        "list_sessions",
        "list_processes",
        "kill_process",
        "read_file",
        "read_multiple_files",
        "write_file",
        "create_directory",
        "list_directory",
        "move_file",
        "get_file_info",
        "edit_block",
        "get_config",
        "set_config_value",
        "review_device_call",
        "get_usage_stats",
        "get_recent_tool_calls",
        "start_search",
        "get_more_search_results",
        "stop_search",
        "list_searches",
        "write_pdf",
        "search_remote_support",
        "read_remote_support_article",
        "report_remote_support_outcome",
    ] {
        allowed.tool(name, json!({})).await.assert_has_errors();
    }
    let list = allowed.request("tools/list", json!({})).await;
    list.assert_ok();
    let tools = list.result()["tools"].as_array().expect("tool list");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "service_status");
}
