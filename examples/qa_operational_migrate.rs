#[cfg(feature = "qa-restricted-runtime")]
fn main() -> std::process::ExitCode {
    assert_eq!(std::env::var("ROXI_QA_RESTRICTED_RUNTIME").as_deref(), Ok("1"));
    let url = std::env::var("ROXI_QA_OWNER_URL").expect("isolated QA owner URL");
    assert!(
        url.strip_prefix("postgres://roxi_test:")
            .and_then(|s| s.split_once('@'))
            .is_some_and(|(p, t)| p.len() >= 32
                && p.bytes().all(|b| b.is_ascii_alphanumeric())
                && t == "127.0.0.1:55440/roxi_remote_commander_operational_qa")
    );
    assert!(matches!(
        std::env::args().nth(1).as_deref(),
        Some("migrate" | "migrate:status")
    ));
    app::mcp::local_oauth::configure(
        app::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_env("DATABASE_URL", url)
            .with_env("ROXI_QA_RESTRICTED_RUNTIME", "1"),
    )
    .run()
}
#[cfg(not(feature = "qa-restricted-runtime"))]
fn main() {
    panic!("Explicit qa-restricted-runtime feature required");
}
