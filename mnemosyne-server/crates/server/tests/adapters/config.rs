use std::collections::HashMap;

use mnemosyne_server::config::{ConfigError, Settings};
use serde_json::Value;

use crate::settings;

/// Settings that belonged to parts the server no longer has.
const IGNORED: [&str; 6] = [
    "APP_NAME",
    "MCP_OAUTH_STORAGE_DIR",
    "REDIS_URL",
    "STALE_ISSUE_DAYS",
    "STALE_PR_DAYS",
    "SYNC_LOCK_TTL_SECONDS",
];

/// The settings of the Python release with their defaults, as environment text.
fn python_settings() -> Vec<(String, String)> {
    let contract = include_str!("../../../../parity/contracts/settings.json");
    let contract: HashMap<String, Value> = serde_json::from_str(contract).unwrap();
    let text = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_owned);
    contract.iter().map(|(name, setting)| (name.clone(), text(&setting["default"]))).collect()
}

fn read(name: &str, value: &str) -> Result<Settings, ConfigError> {
    Settings::from_values([(name.to_owned(), value.to_owned())].into())
}

#[test]
fn every_setting_has_the_default_of_the_python_release() {
    let defaults = Settings::from_values(HashMap::new()).unwrap();
    for (name, value) in python_settings() {
        let mut settings = read(&name, &value).unwrap();
        settings.web = defaults.web.clone(); // Had its own defaults.
        assert!(settings == defaults, "{name}={value}");
    }
}

#[test]
fn the_web_app_uses_this_server_unless_told_otherwise() {
    let local = settings(&[("API_PORT", "8001"), ("CYBERDYNEAUTH_ISSUER", "https://auth.example")]);
    assert_eq!(local.web.api_base_url, "http://localhost:8001");
    assert_eq!(local.web.auth_issuer, "https://auth.example");
    let pinned = settings(&[("PUBLIC_API_BASE_URL", "https://api.example")]);
    assert_eq!(pinned.web.api_base_url, "https://api.example");
}

#[test]
fn every_setting_of_the_python_release_is_read() {
    let defaults = Settings::from_values(HashMap::new()).unwrap();
    for (name, _) in python_settings() {
        let candidates = ["7", "true", "false", "7/hour", "test", "introspect", "docs_only"];
        let has_effect = candidates
            .iter()
            .any(|value| read(&name, value).is_ok_and(|settings| settings != defaults));
        assert_eq!(has_effect, !IGNORED.contains(&name.as_str()), "{name}");
    }
}

#[test]
fn urls_of_the_identity_provider_follow_the_issuer() {
    let derived = settings(&[("CYBERDYNEAUTH_ISSUER", "https://auth.example")]);
    assert_eq!(derived.auth.token_issuer, "https://auth.example");
    assert_eq!(derived.auth.jwks_url, "https://auth.example/.well-known/jwks.json");
    assert_eq!(derived.auth.introspection_url, "https://auth.example/api/v1/auth/introspect");
    assert_eq!(derived.mcp.authorize_url, "https://auth.example/api/v1/auth/oauth2/authorize");
    assert_eq!(derived.mcp.token_url, "https://auth.example/api/v1/auth/oauth2/token");

    let pinned = settings(&[
        ("CYBERDYNEAUTH_ISSUER", "https://auth.example"),
        ("CYBERDYNEAUTH_TOKEN_ISSUER", "custom-iss"),
        ("MCP_OAUTH_TOKEN_URL", "https://other.example/token"),
    ]);
    assert_eq!(pinned.auth.token_issuer, "custom-iss");
    assert_eq!(pinned.mcp.token_url, "https://other.example/token");
}

#[test]
fn database_urls_of_the_python_release_are_accepted() {
    let settings = settings(&[("DATABASE_URL", "postgresql+asyncpg://u:p@db:5432/x")]);
    assert_eq!(settings.database_url, "postgresql://u:p@db:5432/x");
}

#[test]
fn invalid_values_are_refused_by_name() {
    for (name, value) in [
        ("APP_ENV", "prod"),
        ("AUTH_VALIDATION_MODE", "none"),
        ("AUTO_ENABLE_MODE", "everything"),
        ("MCP_PORT", "high"),
        ("MINIO_SECURE", "maybe"),
        ("RATE_LIMIT_DEFAULT", "120"),
        ("RATE_LIMIT_DEFAULT", "many/minute"),
        ("SCHEDULED_SYNC_HOUR", "24"),
        ("SCHEDULED_SYNC_MINUTE", "60"),
    ] {
        let error = read(name, value).err().unwrap().to_string();
        assert!(error.starts_with(name), "{error}");
    }
}

fn validate(changes: &[(&str, &str)]) -> Result<(), String> {
    let mut values = HashMap::from([
        ("APP_ENV", "production"),
        ("TOKEN_ENCRYPTION_KEY", "fernet-key"),
        ("DATABASE_URL", "postgresql://u:p@db:5432/x"),
        ("MINIO_SECRET_KEY", "secret"),
        ("GITHUB_API_BASE_URL", "https://140.82.112.6"),
    ]);
    values.extend(changes.iter().copied());
    let values: Vec<_> = values.into_iter().collect();
    settings(&values).validate().map_err(|error| error.to_string())
}

const NO_SECRETS: [(&str, &str); 3] =
    [("TOKEN_ENCRYPTION_KEY", ""), ("DATABASE_URL", ""), ("MINIO_SECRET_KEY", "")];

#[test]
fn production_needs_every_secret() {
    assert_eq!(validate(&[]), Ok(()));
    for (name, _) in NO_SECRETS {
        for blank in ["", "   "] {
            let expected = format!("missing required production secrets: {name}");
            assert_eq!(validate(&[(name, blank)]), Err(expected));
        }
    }
    let all = "missing required production secrets: \
               DATABASE_URL, MINIO_SECRET_KEY, TOKEN_ENCRYPTION_KEY";
    assert_eq!(validate(&NO_SECRETS), Err(all.to_owned()));
}

#[test]
fn other_environments_start_without_secrets() {
    for environment in ["dev", "test", "staging"] {
        let mut changes = NO_SECRETS.to_vec();
        changes.push(("APP_ENV", environment));
        assert_eq!(validate(&changes), Ok(()), "{environment}");
    }
}

#[test]
fn only_local_environments_may_use_an_internal_github_url() {
    for url in ["https://10.0.0.10/api", "http://169.254.169.254/", "http://localhost:8080"] {
        for environment in ["production", "staging"] {
            let error = validate(&[("APP_ENV", environment), ("GITHUB_API_BASE_URL", url)]);
            assert!(error.unwrap_err().starts_with("GITHUB_API_BASE_URL"), "{environment} {url}");
        }
        for environment in ["dev", "test"] {
            let result = validate(&[("APP_ENV", environment), ("GITHUB_API_BASE_URL", url)]);
            assert_eq!(result, Ok(()), "{environment} {url}");
        }
    }
}
