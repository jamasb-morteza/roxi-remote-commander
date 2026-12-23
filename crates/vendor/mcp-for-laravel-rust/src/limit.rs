//! How often a caller may call a tool.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How many calls are counted at most. Past that, the oldest windows are forgotten.
const MOST_COUNTED: usize = 50_000;

/// Counts calls per caller and tool, in windows of time.
#[derive(Default)]
pub(crate) struct Limiter {
    windows: Mutex<HashMap<(String, String), (Instant, u32)>>,
}

pub(crate) static LIMITER: LazyLock<Limiter> = LazyLock::new(Limiter::default);

impl Limiter {
    /// Counts a call. `Err` with how long to wait when the caller has used up its calls.
    pub(crate) fn admit(
        &self,
        caller: &str,
        tool: &str,
        most: u32,
        per: Duration,
    ) -> Result<(), Duration> {
        let mut windows = self
            .windows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        if windows.len() >= MOST_COUNTED {
            windows.retain(|_, (started, _)| now.duration_since(*started) < per);
        }

        let (started, count) = windows
            .entry((caller.to_owned(), tool.to_owned()))
            .or_insert((now, 0));
        if now.duration_since(*started) >= per {
            *started = now;
            *count = 0;
        }
        if *count >= most {
            return Err(per.saturating_sub(now.duration_since(*started)));
        }
        *count += 1;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caller_has_so_many_calls_in_a_window() {
        let limiter = Limiter::default();
        let minute = Duration::from_secs(60);

        assert!(limiter.admit("anna", "orders_refund", 2, minute).is_ok());
        assert!(limiter.admit("anna", "orders_refund", 2, minute).is_ok());
        let wait = limiter
            .admit("anna", "orders_refund", 2, minute)
            .unwrap_err();
        assert!(wait <= minute && wait > Duration::from_secs(50));
        // Another caller, and another tool, have calls of their own.
        assert!(limiter.admit("ben", "orders_refund", 2, minute).is_ok());
        assert!(limiter.admit("anna", "orders_count", 2, minute).is_ok());
        // A window that is over starts again.
        assert!(limiter.admit("anna", "fast", 1, Duration::ZERO).is_ok());
        assert!(limiter.admit("anna", "fast", 1, Duration::ZERO).is_ok());
    }
}
