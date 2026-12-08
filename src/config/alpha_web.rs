use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct AlphaWeb {
    #[env("ROXI_WEB_INVITE_ONLY", default = false)]
    pub invite_only: bool,
    #[env("ROXI_WEB_TRUSTED_PROXY")]
    pub trusted_proxy: Option<String>,
    #[env("ROXI_WEB_TRUSTED_HOST")]
    pub trusted_host: Option<String>,
}

pub fn registration_open() -> bool {
    let config = laravel::config();
    registration_allowed(config.app.env.as_str()) && !config.section::<AlphaWeb>().invite_only
}

fn registration_allowed(environment: &str) -> bool {
    matches!(environment, "local" | "testing")
}

pub fn trusted_proxy(value: Option<&str>) -> Option<String> {
    let ip: std::net::Ipv4Addr = value?.parse().ok()?;
    Some(ip.to_string())
}

#[cfg(test)]
mod tests {
    use super::{registration_allowed, trusted_proxy};

    #[test]
    fn proxy_trust_accepts_only_single_ipv4_addresses() {
        assert_eq!(trusted_proxy(Some("192.168.50.47")).as_deref(), Some("192.168.50.47"));
        for value in [
            None,
            Some("*"),
            Some("192.168.50.0/24"),
            Some("192.168.50.47,127.0.0.1"),
            Some("invalid"),
        ] {
            assert!(trusted_proxy(value).is_none());
        }
    }

    #[test]
    fn public_registration_is_closed_outside_development() {
        assert!(registration_allowed("local"));
        assert!(registration_allowed("testing"));
        for env in ["production", "staging", "unknown", ""] {
            assert!(!registration_allowed(env));
        }
    }
}
