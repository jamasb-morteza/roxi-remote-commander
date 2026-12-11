use laravel::config::database::Database;
use laravel::config::{self, Env};

fn is_isolated_test_url(url: &str) -> bool {
    let Some((credentials, target)) = url
        .strip_prefix("postgres://roxi_test:")
        .and_then(|s| s.split_once('@'))
    else {
        return false;
    };
    !credentials.is_empty()
        && credentials.bytes().all(|b| b.is_ascii_alphanumeric())
        && matches!(
            target,
            "127.0.0.1:16432/roxi_remote_commander_testing" | "127.0.0.1:5432/roxi_remote_commander_testing"
        )
}

fn staged_test_url(env: &Env, url: &str) -> bool {
    cfg!(feature = "qa-restricted-runtime")
        && env.get::<String>("ROXI_QA_RESTRICTED_RUNTIME").as_deref() == Some("1")
        && url
            .strip_prefix("postgres://roxi_test:")
            .and_then(|s| s.split_once('@'))
            .is_some_and(|(password, target)| {
                password.len() >= 32
                    && password.bytes().all(|b| b.is_ascii_alphanumeric())
                    && target == "127.0.0.1:55440/roxi_remote_commander_operational_qa"
            })
}

#[config::section]
fn database(env: &Env) -> Database {
    let connection = env.get::<String>("DB_CONNECTION").unwrap_or_else(|| "postgres".into());
    assert_eq!(connection, "postgres", "Roxi requires PostgreSQL");
    if env.get::<String>("APP_ENV").as_deref() == Some("testing") {
        let url = env.get::<String>("DATABASE_URL").unwrap_or_default();
        assert!(
            is_isolated_test_url(&url) || staged_test_url(env, &url),
            "Testing requires the isolated Roxi test database and role"
        );
        assert!(
            env.get::<String>("DB_WRITE_URL").is_none_or(|s| s.is_empty())
                && env.get::<String>("DB_READ_HOSTS").is_none_or(|s| s.is_empty())
                && !env.get::<bool>("LARAVEL_CLOUD").unwrap_or(false),
            "Testing disallows database routing overrides"
        );
    }
    Database::from_env(env)
}

#[cfg(test)]
mod tests {
    use super::is_isolated_test_url;
    #[test]
    fn test_database_target_is_fail_closed() {
        assert!(is_isolated_test_url(
            "postgres://roxi_test:fixture@127.0.0.1:16432/roxi_remote_commander_testing"
        ));
        for url in [
            "postgres://roxi_dev:fixture@127.0.0.1:16432/roxi_remote_commander",
            "postgres://roxi_test:fixture@127.0.0.1:16432/roxi_remote_commander",
            "postgres://roxi_test:fixture@remote:16432/roxi_remote_commander_testing",
            "postgres://roxi_test:fixture@127.0.0.1:16432/roxi_remote_commander_testing?host=remote",
            "",
        ] {
            assert!(!is_isolated_test_url(url));
        }
    }
}
