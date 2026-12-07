use app::domains::{
    jobs::dto::{
        job_result::JobResult,
        job_status::{JobState, JobStatus},
    },
    shared::dto::{
        contract_error::{ContractError, ErrorCode, RetryDisposition},
        identifiers::{CorrelationId, OutputCursor},
        output_page::{OutputLine, OutputPage, OutputStream},
        tool_reply::ToolReply,
    },
    terminal::dto::{process_output::ProcessSnapshot, process_requests::ReadProcessOutputRequest},
};
use serde_json::{Value, json};
use uuid::Uuid;

fn catalog() -> Value {
    serde_json::from_str(include_str!("../docs/compatibility/tool-contracts.v1.json")).unwrap()
}
fn correlation() -> CorrelationId {
    CorrelationId(Uuid::parse_str("22222222-2222-4222-8222-222222222222").unwrap())
}

#[test]
fn typed_process_and_job_result_match_catalog_examples() {
    let c = catalog();
    let expected = &c["tools"]["start_process"]["example_response"];
    let snapshot: ProcessSnapshot = serde_json::from_value(expected["data"].clone()).unwrap();
    snapshot.validate_shape().unwrap();
    assert_eq!(serde_json::to_value(ToolReply::Success(snapshot)).unwrap(), *expected);
    let expected = &c["tools"]["get_tool_result"]["example_response"];
    let result: JobResult = serde_json::from_value(expected["data"].clone()).unwrap();
    result.validate_shape().unwrap();
    assert_eq!(serde_json::to_value(ToolReply::Success(result)).unwrap(), *expected);
}

#[test]
fn identifiers_and_pagination_reject_ambiguous_values() {
    for input in [
        json!({}),
        json!({"pid":0}),
        json!({"process_handle":"invalid"}),
        json!({"pid":1,"process_handle":"33333333-3333-4333-8333-333333333333"}),
        json!({"pid":1,"offset":0,"cursor":"fixture"}),
    ] {
        assert!(
            serde_json::from_value::<ReadProcessOutputRequest>(input)
                .map(|request| request.validate_shape().is_err())
                .unwrap_or(true)
        );
    }
    let r: ReadProcessOutputRequest =
        serde_json::from_value(json!({"process_handle":"33333333-3333-4333-8333-333333333333","cursor":"fixture"}))
            .unwrap();
    assert!(r.validate_shape().is_ok());
    assert!(OutputCursor::try_from(String::new()).is_err());
    assert!(OutputCursor::try_from("\n".to_owned()).is_err());
}

#[test]
fn unknown_job_requires_reconciliation_and_is_not_terminal() {
    let c = catalog();
    let mut job: JobStatus =
        serde_json::from_value(c["tools"]["start_process"]["example_response"]["data"]["job"].clone()).unwrap();
    job.exit_code = Some(0);
    assert!(job.validate_shape().is_err());
    job.exit_code = None;
    job.state = JobState::Failed;
    assert!(job.validate_shape().is_err());
    job.state = JobState::Unknown;
    assert!(!job.state.is_terminal());
    assert!(job.validate_shape().is_err());
    job.error = Some(
        ContractError::new(
            ErrorCode::OutcomeUnknown,
            "Reconcile before retry".into(),
            correlation(),
        )
        .unwrap(),
    );
    assert!(job.validate_shape().is_ok());
    job.state = JobState::Succeeded;
    assert!(job.validate_shape().is_err());
    job.error = None;
    job.exit_code = Some(1);
    assert!(job.validate_shape().is_err());
}

#[test]
fn output_pages_enforce_monotonic_sequences_and_cursor() {
    let line = OutputLine {
        sequence: 1,
        stream: OutputStream::Stdout,
        text: "fixture".into(),
    };
    let mut page = OutputPage {
        lines: vec![line.clone(), line],
        next_cursor: None,
        has_more: false,
        truncated: false,
    };
    assert!(page.validate_shape().is_err());
    page.lines[1].sequence = 2;
    page.has_more = true;
    assert!(page.validate_shape().is_err());
    page.next_cursor = Some(OutputCursor::try_from("fixture-cursor".to_owned()).unwrap());
    assert!(page.validate_shape().is_ok());
}

#[test]
fn structured_errors_have_conservative_retry_disposition() {
    let e = ContractError::new(
        ErrorCode::OutcomeUnknown,
        "Reconcile before retry".into(),
        correlation(),
    )
    .unwrap();
    assert_eq!(e.retry, RetryDisposition::AfterReconciliation);
    assert_eq!(
        serde_json::to_value(ToolReply::<Value>::Failure(e)).unwrap(),
        json!({"ok":false,"error":{"code":"outcome_unknown","message":"Reconcile before retry","retry":"after_reconciliation","correlation_id":"22222222-2222-4222-8222-222222222222"}})
    );
    assert_eq!(ErrorCode::PermissionDenied.default_retry(), RetryDisposition::Never);
    assert_eq!(
        ErrorCode::Timeout.default_retry(),
        RetryDisposition::AfterReconciliation
    );
    assert_eq!(ErrorCode::RateLimited.default_retry(), RetryDisposition::AfterBackoff);
}
