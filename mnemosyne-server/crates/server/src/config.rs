//! Settings from environment variables and an optional `.env` file.
//!
//! Names and defaults are those of the Python release. `REDIS_URL`, `SYNC_LOCK_TTL_SECONDS`,
//! `STALE_ISSUE_DAYS`, `STALE_PR_DAYS`, `APP_NAME` and `MCP_OAUTH_STORAGE_DIR` no longer have an
//! effect and are ignored.

use std::collections::HashMap;
use std::fmt::Display;
use std::str::FromStr;
use std::time::Duration;

use mnemosyne_core::app::AppSettings;
use mnemosyne_core::domain::enums::IndexingMode;
use mnemosyne_core::domain::signed_state;

use crate::url_guard::check_public_https;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{name} is not valid: {reason}")]
    Invalid { name: &'static str, reason: String },
    #[error("missing required production secrets: {}", .0.join(", "))]
    MissingSecrets(Vec<&'static str>),
    #[error("cannot read .env: {0}")]
    DotEnv(#[from] dotenvy::Error),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Dev,
    Test,
    Staging,
    Production,
}

impl Environment {
    /// Where internal hosts and missing secrets are tolerated.
    pub fn is_local(self) -> bool {
        matches!(self, Self::Dev | Self::Test)
    }
}

impl FromStr for Environment {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text {
            "dev" => Ok(Self::Dev),
            "test" => Ok(Self::Test),
            "staging" => Ok(Self::Staging),
            "production" => Ok(Self::Production),
            _ => Err("expected dev, test, staging or production".to_owned()),
        }
    }
}

/// How access tokens are checked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ValidationMode {
    /// Locally, against the published keys.
    Jwks,
    /// By asking the identity provider every time.
    Introspect,
}

impl FromStr for ValidationMode {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text {
            "jwks" => Ok(Self::Jwks),
            "introspect" => Ok(Self::Introspect),
            _ => Err("expected jwks or introspect".to_owned()),
        }
    }
}

/// A request limit such as `120/minute`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateLimit {
    pub requests: u32,
    pub window: Duration,
}

impl FromStr for RateLimit {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let parse = || {
            let (requests, period) = text.split_once('/')?;
            let seconds = match period.trim() {
                "second" => 1,
                "minute" => 60,
                "hour" => 3600,
                "day" => 86400,
                _ => return None,
            };
            let requests = requests.trim().parse().ok()?;
            Some(Self { requests, window: Duration::from_secs(seconds) })
        };
        parse().ok_or_else(|| "expected a limit such as '120/minute'".to_owned())
    }
}

/// Has no `Debug`, so that secrets cannot end up in a log.
#[derive(Clone, PartialEq)]
pub struct Settings {
    pub environment: Environment,
    pub database_url: String,
    pub run_migrations_on_boot: bool,
    pub token_encryption_key: String,
    pub storage: Storage,
    pub auth: Auth,
    pub rest: Rest,
    pub mcp: Mcp,
    pub web: Web,
    pub github: GitHub,
    pub openai: OpenAi,
    pub schedule: Schedule,
    pub alerts: Alerts,
    pub code: Code,
}

#[derive(Clone, PartialEq)]
pub struct Storage {
    pub endpoint: String,
    pub access_key: String,
    pub secret_key: String,
    pub bucket: String,
    pub secure: bool,
}

#[derive(Clone, PartialEq)]
pub struct Auth {
    /// Base URL of the identity provider.
    pub issuer: String,
    /// The `iss` claim tokens must have.
    pub token_issuer: String,
    pub jwks_url: String,
    pub introspection_url: String,
    pub token_url: String,
    pub client_id: String,
    pub client_secret: String,
    pub mode: ValidationMode,
    pub jwks_cache_ttl: Duration,
    /// The shortest time between two key downloads, so that tokens with made-up key ids cannot
    /// cause one download each.
    pub jwks_min_refresh: Duration,
    /// Ask the identity provider on administrative operations, so that revoked tokens fail.
    pub introspect_admin: bool,
    pub required_entitlement: String,
    pub service_audience: String,
    pub admin_scope: String,
}

#[derive(Clone, PartialEq)]
pub struct Rest {
    pub port: u16,
    pub cors_allowed_origins: Vec<String>,
    pub public_api_base_url: String,
    pub public_web_base_url: String,
    pub webhook_max_body_bytes: usize,
    pub rate_limits: RateLimits,
}

#[derive(Clone, PartialEq)]
pub struct RateLimits {
    pub enabled: bool,
    pub default: RateLimit,
    pub llm: RateLimit,
    pub webhook: RateLimit,
    pub health: RateLimit,
    /// How many reverse proxies append to `X-Forwarded-For`. 0 = use the peer address.
    pub trusted_proxy_hops: usize,
}

#[derive(Clone, PartialEq)]
pub struct Mcp {
    pub port: u16,
    /// Besides loopback addresses.
    pub allowed_hosts: Vec<String>,
    /// Origins of browser requests.
    pub allowed_origins: Vec<String>,
    pub oauth_enabled: bool,
    pub public_base_url: String,
    pub client_id: String,
    pub client_secret: String,
    pub redirect_path: String,
    pub scopes: Vec<String>,
    pub authorize_url: String,
    pub token_url: String,
}

/// What the web app needs to know. All of it is public.
#[derive(Clone, PartialEq)]
pub struct Web {
    pub port: u16,
    pub api_base_url: String,
    pub auth_issuer: String,
    pub auth_client_id: String,
    pub required_entitlement: String,
}

#[derive(Clone, PartialEq)]
pub struct GitHub {
    pub api_base_url: String,
    pub web_base_url: String,
    /// Longer waits for the rate limit fail the request instead.
    pub rate_limit_max_wait: Duration,
}

#[derive(Clone, PartialEq)]
pub struct OpenAi {
    /// Empty = degraded mode without external models.
    pub api_key: String,
    pub embedding_model: String,
    pub embedding_dimensions: usize,
    pub embedding_max_input_chars: usize,
}

#[derive(Clone, PartialEq)]
pub struct Schedule {
    pub sync_enabled: bool,
    /// Time of the daily run, in UTC.
    pub hour: u32,
    pub minute: u32,
    pub stagger_seconds: f64,
    /// 0 = all.
    pub max_repos_per_run: usize,
    pub discovery_enabled: bool,
    pub auto_enable_new_repos: bool,
    pub auto_enable_mode: IndexingMode,
    pub auto_enable_archived: bool,
    pub default_org_sync_enabled: bool,
    /// 0 = keep everything.
    pub history_retention_days: i64,
}

#[derive(Clone, PartialEq)]
pub struct Alerts {
    /// Empty = no delivery.
    pub webhook_url: String,
    pub digest_enabled: bool,
}

#[derive(Clone, PartialEq)]
pub struct Code {
    pub source_size_cap_bytes: i64,
    pub window_lines: usize,
    pub window_overlap: usize,
}

impl Settings {
    /// Read and validate the settings of this process. Variables win over the `.env` file.
    pub fn load() -> Result<Self, ConfigError> {
        let mut values = HashMap::new();
        match dotenvy::from_path_iter(".env") {
            Ok(file) => {
                for entry in file {
                    let (name, value) = entry?;
                    values.insert(name.to_uppercase(), value);
                }
            }
            Err(error) if error.not_found() => {}
            Err(error) => return Err(error.into()),
        }
        for (name, value) in std::env::vars_os() {
            if let (Ok(name), Ok(value)) = (name.into_string(), value.into_string()) {
                values.insert(name.to_uppercase(), value);
            }
        }
        let settings = Self::from_values(values)?;
        settings.validate()?;
        Ok(settings)
    }

    /// Names must be upper case.
    pub fn from_values(values: HashMap<String, String>) -> Result<Self, ConfigError> {
        let env = Values(values);
        let auth = Auth::read(&env)?;
        Ok(Self {
            environment: env.parse("APP_ENV", "dev")?,
            database_url: env.text("DATABASE_URL", "").replacen("+asyncpg", "", 1),
            run_migrations_on_boot: env.flag("RUN_MIGRATIONS_ON_BOOT", true)?,
            token_encryption_key: env.text("TOKEN_ENCRYPTION_KEY", ""),
            storage: Storage::read(&env)?,
            rest: Rest::read(&env)?,
            mcp: Mcp::read(&env, &auth)?,
            web: Web::read(&env, &auth)?,
            auth,
            github: GitHub::read(&env)?,
            openai: OpenAi::read(&env)?,
            schedule: Schedule::read(&env)?,
            alerts: Alerts::read(&env)?,
            code: Code::read(&env)?,
        })
    }

    fn validate_oauth(&self) -> Result<(), ConfigError> {
        for (name, value) in [
            ("MCP_OAUTH_PUBLIC_BASE_URL", &self.mcp.public_base_url),
            ("MCP_OAUTH_CLIENT_ID", &self.mcp.client_id),
            ("MCP_OAUTH_CLIENT_SECRET", &self.mcp.client_secret),
            ("TOKEN_ENCRYPTION_KEY", &self.token_encryption_key),
        ] {
            if value.trim().is_empty() {
                return Err(invalid(name, "required when MCP_OAUTH_ENABLED is true"));
            }
        }
        let is_secure = self.mcp.public_base_url.starts_with("https://");
        if !is_secure && !self.environment.is_local() {
            return Err(invalid("MCP_OAUTH_PUBLIC_BASE_URL", "must start with https://"));
        }
        Ok(())
    }

    /// Refuse settings that are missing or unsafe in this environment.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.mcp.oauth_enabled {
            self.validate_oauth()?;
        }
        if self.environment.is_local() {
            return Ok(());
        }
        // Requests to this URL carry credentials.
        check_public_https(&self.github.api_base_url, false)
            .map_err(|error| invalid("GITHUB_API_BASE_URL", error))?;
        if self.environment != Environment::Production {
            return Ok(());
        }
        let missing: Vec<_> = [
            ("DATABASE_URL", &self.database_url),
            ("MINIO_SECRET_KEY", &self.storage.secret_key),
            ("TOKEN_ENCRYPTION_KEY", &self.token_encryption_key),
        ]
        .into_iter()
        .filter(|(_, value)| value.trim().is_empty())
        .map(|(name, _)| name)
        .collect();
        if missing.is_empty() { Ok(()) } else { Err(ConfigError::MissingSecrets(missing)) }
    }

    /// The settings of the use cases.
    pub fn app(&self) -> AppSettings {
        AppSettings {
            public_api_base_url: self.rest.public_api_base_url.clone(),
            github_web_base_url: self.github.web_base_url.clone(),
            state_secret: signed_state::derive_secret(&self.token_encryption_key),
            source_size_cap_bytes: self.code.source_size_cap_bytes,
            code_window_lines: self.code.window_lines,
            code_window_overlap: self.code.window_overlap,
            default_org_sync_enabled: self.schedule.default_org_sync_enabled,
            scheduled_discovery_enabled: self.schedule.discovery_enabled,
            scheduled_sync_stagger_seconds: self.schedule.stagger_seconds,
            scheduled_sync_max_repos_per_run: self.schedule.max_repos_per_run,
            auto_enable_new_repos: self.schedule.auto_enable_new_repos,
            auto_enable_mode: self.schedule.auto_enable_mode,
            auto_enable_archived: self.schedule.auto_enable_archived,
            alert_digest_enabled: self.alerts.digest_enabled,
            history_retention_days: self.schedule.history_retention_days,
        }
    }
}

impl Storage {
    fn read(env: &Values) -> Result<Self, ConfigError> {
        Ok(Self {
            endpoint: env.text("MINIO_ENDPOINT", "localhost:9000"),
            access_key: env.text("MINIO_ACCESS_KEY", "mnemosyne"),
            secret_key: env.text("MINIO_SECRET_KEY", ""),
            bucket: env.text("MINIO_BUCKET", "mnemosyne-artifacts"),
            secure: env.flag("MINIO_SECURE", false)?,
        })
    }
}

impl Auth {
    fn read(env: &Values) -> Result<Self, ConfigError> {
        let issuer =
            env.text("CYBERDYNEAUTH_ISSUER", "https://auth.backend.coolify.cyberdynecorp.ai");
        Ok(Self {
            token_issuer: env.text_or("CYBERDYNEAUTH_TOKEN_ISSUER", || issuer.clone()),
            jwks_url: env
                .text_or("CYBERDYNEAUTH_JWKS_URL", || format!("{issuer}/.well-known/jwks.json")),
            introspection_url: format!("{issuer}/api/v1/auth/introspect"),
            token_url: format!("{issuer}/api/v1/auth/oauth2/token"),
            client_id: env.text("CYBERDYNEAUTH_CLIENT_ID", ""),
            client_secret: env.text("CYBERDYNEAUTH_CLIENT_SECRET", ""),
            mode: env.parse("AUTH_VALIDATION_MODE", "jwks")?,
            jwks_cache_ttl: env.seconds("AUTH_JWKS_CACHE_TTL_SECONDS", "3600")?,
            jwks_min_refresh: env.seconds("AUTH_JWKS_MIN_REFRESH_SECONDS", "30")?,
            introspect_admin: env.flag("AUTH_FORCE_INTROSPECT_ADMIN", true)?,
            issuer,
            required_entitlement: env.text("REQUIRED_ENTITLEMENT", "mnemosyne"),
            service_audience: env.text("SERVICE_AUDIENCE", "mnemosyne"),
            admin_scope: env.text("ADMIN_SCOPE", "mnemosyne:admin"),
        })
    }
}

impl Rest {
    fn read(env: &Values) -> Result<Self, ConfigError> {
        let origins = env.text(
            "CORS_ALLOWED_ORIGINS",
            "https://mnemosyne.coolify.cyberdynecorp.ai,http://localhost:5173,http://localhost:3000",
        );
        Ok(Self {
            port: env.parse("API_PORT", "8000")?,
            cors_allowed_origins: origins
                .split(',')
                .map(str::trim)
                .filter(|origin| !origin.is_empty())
                .map(str::to_owned)
                .collect(),
            public_api_base_url: env
                .text("PUBLIC_API_BASE_URL", "https://mnemosyne.backend.coolify.cyberdynecorp.ai"),
            public_web_base_url: env
                .text("PUBLIC_WEB_BASE_URL", "https://mnemosyne.coolify.cyberdynecorp.ai"),
            webhook_max_body_bytes: env.parse("WEBHOOK_MAX_BODY_BYTES", "1048576")?,
            rate_limits: RateLimits {
                enabled: env.flag("RATE_LIMIT_ENABLED", true)?,
                default: env.parse("RATE_LIMIT_DEFAULT", "120/minute")?,
                llm: env.parse("RATE_LIMIT_LLM", "20/minute")?,
                webhook: env.parse("RATE_LIMIT_WEBHOOK", "60/minute")?,
                health: env.parse("RATE_LIMIT_HEALTH", "120/minute")?,
                trusted_proxy_hops: env.parse("RATE_LIMIT_TRUSTED_PROXY_HOPS", "1")?,
            },
        })
    }
}

impl Mcp {
    fn read(env: &Values, auth: &Auth) -> Result<Self, ConfigError> {
        let authorize_url = || format!("{}/api/v1/auth/oauth2/authorize", auth.issuer);
        let scopes = env.text("MCP_OAUTH_SCOPES", "openid profile email offline_access");
        Ok(Self {
            port: env.parse("MCP_PORT", "8100")?,
            allowed_hosts: env.list("FASTMCP_HTTP_ALLOWED_HOSTS")?,
            allowed_origins: env.list("FASTMCP_HTTP_ALLOWED_ORIGINS")?,
            oauth_enabled: env.flag("MCP_OAUTH_ENABLED", false)?,
            public_base_url: env.text("MCP_OAUTH_PUBLIC_BASE_URL", ""),
            client_id: env.text("MCP_OAUTH_CLIENT_ID", ""),
            client_secret: env.text("MCP_OAUTH_CLIENT_SECRET", ""),
            redirect_path: env.text("MCP_OAUTH_REDIRECT_PATH", "/auth/callback"),
            scopes: scopes.split_whitespace().map(str::to_owned).collect(),
            authorize_url: env.text_or("MCP_OAUTH_AUTHORIZE_URL", authorize_url),
            token_url: env.text_or("MCP_OAUTH_TOKEN_URL", || auth.token_url.clone()),
        })
    }
}

impl Web {
    fn read(env: &Values, auth: &Auth) -> Result<Self, ConfigError> {
        let local_api = || format!("http://localhost:{}", env.text("API_PORT", "8000"));
        Ok(Self {
            port: env.parse("WEB_PORT", "3000")?,
            api_base_url: env.text_or("PUBLIC_API_BASE_URL", local_api),
            auth_issuer: env.text_or("PUBLIC_AUTH_ISSUER", || auth.issuer.clone()),
            auth_client_id: env.text("PUBLIC_AUTH_CLIENT_ID", "cyb_W6D9o0J3y1PnHcN4"),
            required_entitlement: env
                .text_or("PUBLIC_REQUIRED_ENTITLEMENT", || auth.required_entitlement.clone()),
        })
    }
}

impl GitHub {
    fn read(env: &Values) -> Result<Self, ConfigError> {
        Ok(Self {
            api_base_url: env.text("GITHUB_API_BASE_URL", "https://api.github.com"),
            web_base_url: env.text("GITHUB_WEB_BASE_URL", "https://github.com"),
            rate_limit_max_wait: env.seconds("GITHUB_RATE_LIMIT_MAX_WAIT_SECONDS", "60")?,
        })
    }
}

impl OpenAi {
    fn read(env: &Values) -> Result<Self, ConfigError> {
        Ok(Self {
            api_key: env.text("OPENAI_API_KEY", ""),
            embedding_model: env.text("EMBEDDING_MODEL", "text-embedding-3-small"),
            embedding_dimensions: env.parse("EMBEDDING_DIMENSIONS", "1536")?,
            embedding_max_input_chars: env.parse("EMBEDDING_MAX_INPUT_CHARS", "16000")?,
        })
    }
}

impl Schedule {
    fn read(env: &Values) -> Result<Self, ConfigError> {
        Ok(Self {
            sync_enabled: env.flag("SCHEDULED_SYNC_ENABLED", true)?,
            hour: env.below("SCHEDULED_SYNC_HOUR", "3", 24)?,
            minute: env.below("SCHEDULED_SYNC_MINUTE", "0", 60)?,
            stagger_seconds: env.parse("SCHEDULED_SYNC_STAGGER_SECONDS", "5.0")?,
            max_repos_per_run: env.parse("SCHEDULED_SYNC_MAX_REPOS_PER_RUN", "0")?,
            discovery_enabled: env.flag("SCHEDULED_DISCOVERY_ENABLED", true)?,
            auto_enable_new_repos: env.flag("AUTO_ENABLE_NEW_REPOS", true)?,
            auto_enable_mode: env.parse("AUTO_ENABLE_MODE", "project_intelligence")?,
            auto_enable_archived: env.flag("AUTO_ENABLE_ARCHIVED", false)?,
            default_org_sync_enabled: env.flag("DEFAULT_ORG_SYNC_ENABLED", true)?,
            history_retention_days: env.parse("HISTORY_RETENTION_DAYS", "365")?,
        })
    }
}

impl Alerts {
    fn read(env: &Values) -> Result<Self, ConfigError> {
        Ok(Self {
            webhook_url: env.text("ALERT_WEBHOOK_URL", ""),
            digest_enabled: env.flag("ALERT_DIGEST_ENABLED", true)?,
        })
    }
}

impl Code {
    fn read(env: &Values) -> Result<Self, ConfigError> {
        Ok(Self {
            source_size_cap_bytes: env.parse("SOURCE_SIZE_CAP_BYTES", "524288")?,
            window_lines: env.parse("CODE_WINDOW_LINES", "80")?,
            window_overlap: env.parse("CODE_WINDOW_OVERLAP", "10")?,
        })
    }
}

fn invalid(name: &'static str, reason: impl Display) -> ConfigError {
    ConfigError::Invalid { name, reason: reason.to_string() }
}

struct Values(HashMap<String, String>);

impl Values {
    fn text(&self, name: &str, default: &str) -> String {
        self.0.get(name).map_or(default, String::as_str).to_owned()
    }

    /// Text that is derived from other settings when it is empty.
    fn text_or(&self, name: &str, derive: impl FnOnce() -> String) -> String {
        self.0.get(name).filter(|text| !text.is_empty()).cloned().unwrap_or_else(derive)
    }

    fn parse<T: FromStr<Err: Display>>(
        &self,
        name: &'static str,
        default: &str,
    ) -> Result<T, ConfigError> {
        self.text(name, default).trim().parse().map_err(|error| invalid(name, error))
    }

    fn below(&self, name: &'static str, default: &str, limit: u32) -> Result<u32, ConfigError> {
        let value = self.parse(name, default)?;
        if value < limit {
            return Ok(value);
        }
        Err(invalid(name, format_args!("must be below {limit}")))
    }

    fn seconds(&self, name: &'static str, default: &str) -> Result<Duration, ConfigError> {
        self.parse(name, default).map(Duration::from_secs)
    }

    /// A JSON list of texts.
    fn list(&self, name: &'static str) -> Result<Vec<String>, ConfigError> {
        let text = self.text(name, "");
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        serde_json::from_str(&text).map_err(|error| invalid(name, error))
    }

    fn flag(&self, name: &'static str, default: bool) -> Result<bool, ConfigError> {
        let Some(text) = self.0.get(name) else { return Ok(default) };
        match text.to_lowercase().as_str() {
            "1" | "true" | "yes" | "on" | "t" | "y" => Ok(true),
            "0" | "false" | "no" | "off" | "f" | "n" => Ok(false),
            _ => Err(invalid(name, "expected true or false")),
        }
    }
}
