use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct AlphaWeb {
    #[env("ROXI_WEB_INVITE_ONLY", default = false)]
    pub invite_only: bool,
    #[env("ROXI_GOOGLE_ONLY", default = false)]
    pub google_only: bool,
    #[env("ROXI_WEB_LOCAL_AUTH", default = false)]
    pub local_auth: bool,
    #[env("ROXI_WEB_ENROLLMENT_ENABLED", default = false)]
    pub enrollment_enabled: bool,
    #[env("ROXI_BOOTSTRAP_ROOT_HEX")]
    pub bootstrap_root_hex: Option<String>,
    #[env("ROXI_BOOTSTRAP_ISSUER_ORIGIN")]
    pub bootstrap_issuer_origin: Option<String>,
    #[env("ROXI_BOOTSTRAP_GATEWAY_ORIGIN")]
    pub bootstrap_gateway_origin: Option<String>,
    #[env("GOOGLE_CLIENT_ID")]
    pub google_client_id: Option<String>,
    #[env("ROXI_WEB_TRUSTED_PROXY")]
    pub trusted_proxy: Option<String>,
    #[env("ROXI_WEB_TRUSTED_HOST")]
    pub trusted_host: Option<String>,
    #[env("ROXI_PRODUCTION_OPERATIONS_ENABLED", default = false)]
    pub production_operations_enabled: bool,
}

pub fn production_operations_enabled_in(config: &laravel::config::Config) -> bool {
    operations_allowed(
        config.app.env.as_str(),
        config.section::<AlphaWeb>().production_operations_enabled,
    )
}

pub fn production_operations_enabled() -> bool {
    production_operations_enabled_in(&laravel::config())
}

pub fn operations_enabled() -> bool {
    let config = laravel::config();
    config.app.env.as_str() == "testing" || production_operations_enabled_in(&config)
}

pub fn env_production_operations_enabled() -> bool {
    std::env::var("APP_ENV").as_deref() == Ok("production")
        && matches!(
            std::env::var("ROXI_PRODUCTION_OPERATIONS_ENABLED").as_deref(),
            Ok("true" | "1")
        )
}

fn operations_allowed(environment: &str, opted_in: bool) -> bool {
    environment == "production" && opted_in
}

pub fn google_only() -> bool {
    laravel::config().section::<AlphaWeb>().google_only
}

pub fn local_auth() -> bool {
    let config = laravel::config();
    let alpha = config.section::<AlphaWeb>();
    alpha.local_auth && !alpha.google_only
}

pub fn mail_verification_enabled() -> bool {
    !google_only() && !local_auth()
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
    let alpha = config.section::<AlphaWeb>();
    registration_allowed(config.app.env.as_str(), alpha.local_auth) && !alpha.invite_only && !alpha.google_only
}

fn registration_allowed(environment: &str, local_auth: bool) -> bool {
    matches!(environment, "local" | "testing") || (environment == "production" && local_auth)
}

pub fn trusted_proxy(value: Option<&str>) -> Option<String> {
    let ip: std::net::Ipv4Addr = value?.parse().ok()?;
    Some(ip.to_string())
}

#[cfg(test)]
mod tests {
    use super::{operations_allowed, registration_allowed, trusted_proxy};

    #[test]
    fn production_operations_switch_is_fail_closed() {
        assert!(operations_allowed("production", true));
        for (env, flag) in [
            ("production", false),
            ("local", true),
            ("local", false),
            ("staging", true),
            ("testing", true),
            ("", true),
        ] {
            assert!(!operations_allowed(env, flag));
        }
    }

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
        assert!(registration_allowed("local", false));
        assert!(registration_allowed("testing", false));
        assert!(registration_allowed("production", true));
        assert!(!registration_allowed("staging", true));
        for env in ["production", "staging", "unknown", ""] {
            assert!(!registration_allowed(env, false));
        }
    }
}

// Public pairing is a separate opt-in; bearer credentials and remote operations
// remain restricted to their existing transport policies.
pub fn enrollment_allowed(request: &laravel::prelude::Request) -> bool {
    let config = laravel::config();
    let alpha = config.section::<AlphaWeb>();
    config.app.env.as_str() == "testing"
        || (config.app.env.as_str() == "production"
            && alpha.enrollment_enabled
            && request.is_secure()
            && trusted_proxy(alpha.trusted_proxy.as_deref()).is_some()
            && alpha
                .trusted_host
                .as_ref()
                .is_some_and(|host| !host.is_empty() && request.host() == host.as_str()))
}
