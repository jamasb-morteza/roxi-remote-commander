use app::domains::{
    filesystem::dto::file_requests::{ReadFileRequest, WriteFileRequest},
    terminal::dto::process_requests::{ReadProcessOutputRequest, StartProcessRequest},
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyRequest {}

fn validate(tool: &str, arguments: Value) -> Result<(), String> {
    match tool {
        "start_process" => serde_json::from_value::<StartProcessRequest>(arguments)
            .map_err(|e| e.to_string())?
            .validate_shape()
            .map_err(str::to_owned),
        "read_process_output" => serde_json::from_value::<ReadProcessOutputRequest>(arguments)
            .map_err(|e| e.to_string())?
            .validate_shape()
            .map_err(str::to_owned),
        "read_file" => serde_json::from_value::<ReadFileRequest>(arguments)
            .map_err(|e| e.to_string())?
            .validate_shape()
            .map_err(str::to_owned),
        "write_file" => serde_json::from_value::<WriteFileRequest>(arguments)
            .map_err(|e| e.to_string())?
            .validate_shape()
            .map_err(str::to_owned),
        "get_config" | "list_sessions" => serde_json::from_value::<EmptyRequest>(arguments)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        _ => Err("unrecognized fixture tool".to_owned()),
    }
}

#[test]
fn synthetic_compatibility_requests_parse() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/desktop_commander/requests.json")).unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 7);
    for case in cases {
        let tool = case["tool"].as_str().unwrap();
        assert!(
            validate(tool, case["arguments"].clone()).is_ok(),
            "fixture failed: {tool}"
        );
    }
}

#[test]
fn invalid_and_out_of_scope_shapes_are_rejected() {
    let invalid = [
        ("start_process", json!({"command":""})),
        ("start_process", json!({"command":"fixture","timeout_ms":-1})),
        (
            "start_process",
            json!({"command":"fixture","deviceId":"not-a-domain-field"}),
        ),
        ("read_process_output", json!({"pid":0})),
        ("read_process_output", json!({"pid":-1})),
        ("read_process_output", json!({"pid":1234,"length":1001})),
        ("read_file", json!({"path":"https://example.invalid","isUrl":true})),
        ("read_file", json!({"path":""})),
        (
            "write_file",
            json!({"path":"/workspace/example.txt","content":"fixture","mode":"invalid"}),
        ),
        ("list_sessions", json!({"unexpected":true})),
    ];
    for (tool, arguments) in invalid {
        assert!(validate(tool, arguments).is_err(), "accepted invalid {tool}");
    }
}

#[test]
fn caller_wait_is_bounded_and_not_a_job_deadline() {
    let request: StartProcessRequest = serde_json::from_value(json!({"command":"fixture","timeout_ms":60000})).unwrap();
    assert_eq!(request.wait_ms(), 3000);
}
