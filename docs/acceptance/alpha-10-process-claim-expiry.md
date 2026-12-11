# ALPHA-10 — Lost initial Process Claim reply

The opt-in development fixture issues a first-party OAuth token, submits the scoped process intent through MCP, and approves it through the real native daemon. In the authenticated loopback mTLS QA listener, the database Claim commits normally; the listener then closes the session without sending its lease reply. This branch is compiled only with the local OAuth and QA fault features; there is no wire control for enabling it.

The fixture verifies the stored 120-second lease and absence of GO, receipt, or local Process journal record. A restarted daemon cannot reconcile without local proof, either before or after actual PostgreSQL-clock expiry. It runs the existing maintenance action at expiry, confirms only one terminal transition across two calls, then verifies empty terminal output, no receipt, one logical quota charge, and the exact audit sequence `created,claimed,unknown`. No lease timestamps or clocks are modified by the test.

The lost-Claim scenario passed in 124.33 seconds on the isolated joolio-dev test database. This covers that specific release gate only. It does not activate production execution, prove off-host operation, or complete the other ALPHA-10 acceptance criteria.

## Reproduce

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
qa=$(mktemp -d)
trap 'rm -f -- "$qa/roxi-agent"; rmdir -- "$qa"' EXIT
install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent" ROXI_QA_PROCESS_ONLY=1 ROXI_QA_PROCESS_RECOVERY=claim_loss
bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
```
