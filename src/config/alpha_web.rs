use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct AlphaWeb {
    #[env("ROXI_WEB_INVITE_ONLY", default = false)]
    pub invite_only: bool,
    #[env("ROXI_GOOGLE_ONLY", default = false)]
    pub google_only: bool,
    #[env("GOOGLE_CLIENT_ID")]
    pub google_client_id: Option<String>,
    #[env("ROXI_WEB_TRUSTED_PROXY")]
    pub trusted_proxy: Option<String>,
    #[env("ROXI_WEB_TRUSTED_HOST")]
    pub trusted_host: Option<String>,
}

pub fn google_only() -> bool {
    laravel::config().section::<AlphaWeb>().google_only
}

pub fn google_client_id() -> Option<String> {
    let config = laravel::config();
    let alpha = config.section::<AlphaWeb>();
    alpha
        .google_client_id
        .as_ref()
        .filter(|id| valid_google_client_id(id))
        .cloned()
}

pub fn valid_google_client_id(id: &str) -> bool {
    id.strip_suffix(".apps.googleusercontent.com").is_some_and(|prefix| {
        !prefix.is_empty() && prefix.len() <= 200 && prefix.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

pub fn registration_open() -> bool {
    let config = laravel::config();
    registration_allowed(config.app.env.as_str())
        && !config.section::<AlphaWeb>().invite_only
        && !config.section::<AlphaWeb>().google_only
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
