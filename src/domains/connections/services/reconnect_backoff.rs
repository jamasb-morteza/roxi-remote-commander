//! Bounded reconnect policy for the future multi-profile supervisor.
use std::time::Duration;
#[derive(Default, Debug)]
pub struct ReconnectBackoff {
    failures: u32,
}
impl ReconnectBackoff {
    /// A caller provides fresh per-profile entropy; use a random source in the native agent.
    /// Equal jitter, minimum one second, maximum sixty seconds.
    pub fn next_delay(&mut self, entropy: u64) -> Duration {
        let cap = (2u64.pow(self.failures.min(6))).min(60);
        self.failures = self.failures.saturating_add(1);
        let min = (cap / 2).max(1);
        Duration::from_secs(min + entropy % (cap - min + 1))
    }
    pub fn reset(&mut self) {
        self.failures = 0;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_is_bounded_and_each_profile_is_independent() {
        let mut a = ReconnectBackoff::default();
        let mut b = ReconnectBackoff::default();
        for i in 0..100 {
            let d = a.next_delay(i);
            assert!((1..=60).contains(&d.as_secs()));
        }
        assert_eq!(b.next_delay(42).as_secs(), 1);
        assert!(a.next_delay(42).as_secs() >= 30);
        a.reset();
        assert_eq!(a.next_delay(42).as_secs(), 1);
    }
}
