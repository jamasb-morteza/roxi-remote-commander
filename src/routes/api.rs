use crate::domains::credentials::http::handlers::agent;
use laravel::http::middleware::Throttle;
use laravel::prelude::*;
use serde_json::json;

pub fn routes(route: &mut Router) {
    route.get("/version", async || Json(json!({ "laravel": laravel::VERSION })));

    route
        .get("/agent/v1/bootstrap", agent::bootstrap)
        .middleware(Throttle::per_minute(20).bucket("agent-bootstrap"));
    route
        .post("/agent/v1/pairing/managed/begin", agent::begin_managed)
        .middleware(Throttle::per_minute(10).bucket("agent-begin"));
    route
        .post("/agent/v1/pairing/managed/cancel", agent::cancel_managed)
        .middleware(Throttle::per_minute(10).bucket("agent-cancel"));
    route
        .post("/agent/v1/pairing/managed/claim", agent::claim_managed)
        .middleware(Throttle::per_minute(10).bucket("agent-claim"));
    route
        .post("/agent/v1/pairing/begin", agent::begin)
        .middleware(Throttle::per_minute(10).bucket("agent-begin"));
    route
        .post("/agent/v1/pairing/status", agent::status)
        .middleware(Throttle::per_minute(30).bucket("agent-pairing-status"));
    route
        .post("/agent/v1/pairing/claim", agent::claim)
        .middleware(Throttle::per_minute(10).bucket("agent-claim"));
    route
        .post("/agent/v1/auth/challenge", agent::challenge)
        .middleware(Throttle::per_minute(30).bucket("agent-challenge"));
    route
        .post("/agent/v1/auth/exchange", agent::exchange)
        .middleware(Throttle::per_minute(30).bucket("agent-exchange"));
    route
        .get("/agent/v1/auth/identity", agent::whoami)
        .middleware(Throttle::per_minute(60).bucket("agent-identity"));
    route
        .post(
            "/agent/v1/telemetry",
            crate::domains::monitoring::http::handlers::monitoring::submit,
        )
        .middleware(Throttle::per_minute(20).bucket("agent-telemetry"));
    route
        .get(
            "/agent/v1/jobs/{id}",
            crate::domains::jobs::http::handlers::read_lease::offer,
        )
        .middleware(Throttle::per_minute(30).bucket("read-intent-offer"));
    route
        .post(
            "/agent/v1/jobs/{id}/claim",
            crate::domains::jobs::http::handlers::read_lease::claim,
        )
        .middleware(Throttle::per_minute(15).bucket("read-intent-claim"));
    route
        .post(
            "/agent/v1/jobs/{id}/complete",
            crate::domains::jobs::http::handlers::read_lease::complete,
        )
        .middleware(Throttle::per_minute(15).bucket("read-intent-complete"));
    route.fallback(async || laravel::abort(404));
}
