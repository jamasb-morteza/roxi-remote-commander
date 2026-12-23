//! What the application chose on the provider, for the rest of the package.

use std::time::Duration;

use crate::Abilities;
use crate::plain::{self, WithoutChecksum};

/// The provider's choices, registered as a service.
#[derive(Debug, Clone)]
pub(crate) struct Settings {
    pub(crate) prefix: String,
    pub(crate) abilities: Abilities,
    pub(crate) lifetime_days: u16,
    pub(crate) max_lifetime_days: u16,
    pub(crate) max_tokens_per_holder: u64,
    pub(crate) max_lookups_at_once: u32,
    pub(crate) without_checksum: WithoutChecksum,
    pub(crate) keep_expired_for: Duration,
    pub(crate) prune_at: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            prefix: "lrt".to_owned(),
            abilities: Abilities::default(),
            lifetime_days: 90,
            max_lifetime_days: 365,
            max_tokens_per_holder: 20,
            max_lookups_at_once: 100,
            without_checksum: WithoutChecksum::Refused,
            keep_expired_for: Duration::from_hours(24),
            prune_at: "03:17".to_owned(),
        }
    }
}

impl Settings {
    /// Whether the application's choices make sense, checked when it boots.
    pub(crate) fn check(&self) -> laravel::Result<()> {
        if !plain::is_prefix(&self.prefix) {
            return Err(laravel::abort_with(
                500,
                format!(
                    "The token prefix `{}` must be 1 to {} lowercase letters and digits.",
                    self.prefix,
                    plain::LONGEST_PREFIX,
                ),
            ));
        }
        if self.lifetime_days == 0 || self.lifetime_days > self.max_lifetime_days {
            return Err(laravel::abort_with(
                500,
                format!(
                    "A token's lifetime, {} days, must be at least 1 and at most the longest, {} days.",
                    self.lifetime_days, self.max_lifetime_days,
                ),
            ));
        }
        if self.max_tokens_per_holder == 0 {
            return Err(laravel::abort_with(500, "A holder must be allowed at least one token."));
        }
        if self.max_lookups_at_once == 0 {
            return Err(laravel::abort_with(
                500,
                "An address must be allowed at least one token lookup at once.",
            ));
        }
        if let Some(name) = self.abilities.duplicate() {
            return Err(laravel::abort_with(
                500,
                format!("The ability `{name}` is declared twice."),
            ));
        }

        Ok(())
    }

    /// The lifetimes the token page offers, in days: a week, a month, a quarter and a year as far as the application
    /// allows, with its own choice and its longest.
    #[cfg(feature = "ui")]
    pub(crate) fn offered_lifetimes(&self) -> Vec<u16> {
        let mut days: Vec<u16> = [7, 30, 90, 365]
            .into_iter()
            .chain([self.lifetime_days, self.max_lifetime_days])
            .filter(|days| *days <= self.max_lifetime_days)
            .collect();
        days.sort_unstable();
        days.dedup();
        days
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_pass_the_check() -> laravel::Result<()> {
        Settings::default().check()
    }

    #[test]
    fn a_misshapen_prefix_stops_the_boot() {
        for prefix in ["", "Cm", "c_m", "abcdefghijklmnopq"] {
            let settings = Settings {
                prefix: prefix.to_owned(),
                ..Settings::default()
            };
            assert!(settings.check().is_err(), "{prefix}");
        }
    }

    #[test]
    fn a_lifetime_beyond_the_longest_or_no_token_at_all_stops_the_boot() {
        for (lifetime_days, max_lifetime_days, max_tokens_per_holder) in [(0, 365, 20), (400, 365, 20), (90, 365, 0)] {
            let settings = Settings {
                lifetime_days,
                max_lifetime_days,
                max_tokens_per_holder,
                ..Settings::default()
            };
            assert!(settings.check().is_err());
        }
        let no_lookups = Settings {
            max_lookups_at_once: 0,
            ..Settings::default()
        };
        assert!(no_lookups.check().is_err());
    }

    #[cfg(feature = "ui")]
    #[test]
    fn the_page_offers_the_usual_lifetimes_up_to_the_longest_with_the_applications_own() {
        let settings = Settings {
            lifetime_days: 14,
            max_lifetime_days: 60,
            ..Settings::default()
        };

        assert_eq!(settings.offered_lifetimes(), [7, 14, 30, 60]);
        assert_eq!(Settings::default().offered_lifetimes(), [7, 30, 90, 365]);
    }
}
