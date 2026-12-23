use std::sync::Arc;

use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use mnemosyne_core::domain::api_keys;
use mnemosyne_core::domain::entities::{ApiKey, now};
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::{ApiKeyStore, AuthError, Authenticator};
use mnemosyne_core::testing::{TestApp, days_ago};
use mnemosyne_server::auth::{ApiKeyAuthenticator, TokenAuthenticator};
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::matchers::{body_string_contains, header, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::rsa::{KEY, TestKey};
use crate::{calls, http, json as answer, on, once, settings};

const JWKS: &str = "/.well-known/jwks.json";
const INTROSPECT: &str = "/api/v1/auth/introspect";
const TOKEN: &str = "/api/v1/auth/oauth2/token";

/// An identity provider that publishes one key and issues service tokens.
struct Provider {
    server: MockServer,
}

impl Provider {
    async fn start() -> Self {
        let provider = Self { server: MockServer::start().await };
        on(&provider.server, "GET", JWKS, answer(json!({"keys": [KEY.jwk("k1")]}))).await;
        let service_token = answer(json!({"access_token": "svc-token", "expires_in": 900}));
        on(&provider.server, "POST", TOKEN, service_token).await;
        provider
    }

    async fn introspects(self, claims: Value) -> Self {
        on(&self.server, "POST", INTROSPECT, answer(claims)).await;
        self
    }

    fn authenticator(&self, extra: &[(&str, &str)]) -> TokenAuthenticator {
        let issuer = self.server.uri();
        let mut values = vec![
            ("CYBERDYNEAUTH_ISSUER", issuer.as_str()),
            ("CYBERDYNEAUTH_CLIENT_ID", "mnemosyne-backend"),
            ("CYBERDYNEAUTH_CLIENT_SECRET", "secret"),
        ];
        values.extend(extra);
        TokenAuthenticator::new(http(), &settings(&values).auth)
    }

    /// A valid token with `changes` applied to its claims. Null removes a claim.
    fn token(&self, changes: Value) -> String {
        sign(&KEY, "k1", self.claims(changes))
    }

    fn claims(&self, changes: Value) -> Value {
        let mut claims = json!({
            "iss": self.server.uri(),
            "sub": "user-1",
            "exp": now().timestamp() + 600,
            "entitlements": ["mnemosyne"],
        });
        for (name, value) in changes.as_object().unwrap() {
            if value.is_null() {
                claims.as_object_mut().unwrap().remove(name);
            } else {
                claims[name] = value.clone();
            }
        }
        claims
    }
}

fn sign(key: &TestKey, kid: &str, claims: Value) -> String {
    let header = Header { kid: Some(kid.to_owned()), ..Header::new(Algorithm::RS256) };
    encode(&header, &claims, &EncodingKey::from_rsa_pem(key.pem.as_bytes()).unwrap()).unwrap()
}

fn invalid(result: Result<CallerIdentity, AuthError>) -> String {
    match result {
        Err(AuthError::InvalidToken(reason)) => reason,
        other => panic!("expected an invalid token, got {other:?}"),
    }
}

fn is_unavailable(result: &Result<CallerIdentity, AuthError>) -> bool {
    matches!(result, Err(AuthError::Unavailable(_)))
}

// -- local validation ----------------------------------------------------------------

#[tokio::test]
async fn a_valid_token_identifies_the_caller_without_asking_the_provider() {
    let provider = Provider::start().await;
    let token = provider.token(json!({
        "username": "satoshi", "scope": "mnemosyne:admin openid", "aud": "mnemosyne",
        "orgs": [{"github_login": "CyberDyne"}],
    }));
    let caller = provider.authenticator(&[]).verify(&token, false).await.unwrap();
    assert_eq!(caller.subject, "user-1");
    assert_eq!(caller.username.as_deref(), Some("satoshi"));
    assert!(caller.can_access("mnemosyne", "other"));
    assert!(caller.can_administer("mnemosyne:admin"));
    assert!(!caller.is_admin && !caller.is_read_only);
    assert_eq!(caller.allowed_organizations("mnemosyne"), Some(["cyberdyne".to_owned()].into()));
    assert_eq!(calls(&provider.server, INTROSPECT).await, 0);
}

#[tokio::test]
async fn tokens_that_fail_any_check_are_refused_alike() {
    let provider = Provider::start().await;
    let authenticator = provider.authenticator(&[]);
    let at = |offset: i64| now().timestamp() + offset;
    for changes in [
        json!({"exp": at(-10)}),
        json!({"exp": null}),
        json!({"nbf": at(600)}),
        json!({"sub": null}),
        json!({"iss": "https://evil.test"}),
        json!({"iss": "cyberdyne-auth"}),
        json!({"iss": null}),
        json!({"aud": "some-other-service"}),
        json!({"aud": ["a", "b"]}),
        json!({"aud": 12345}),
    ] {
        let result = authenticator.verify(&provider.token(changes.clone()), false).await;
        assert_eq!(invalid(result), "token validation failed", "{changes}");
    }
}

#[tokio::test]
async fn forged_tokens_are_refused() {
    let provider = Provider::start().await;
    let authenticator = provider.authenticator(&[]);
    let claims = provider.claims(json!({"is_admin": true}));

    let other_key = sign(&TestKey::generate(), "k1", claims.clone());
    assert_eq!(invalid(authenticator.verify(&other_key, false).await), "token validation failed");

    // Signed with the public key as if it were a shared secret.
    let header = Header { kid: Some("k1".to_owned()), ..Header::new(Algorithm::HS256) };
    let public = KEY.jwk("k1")["n"].as_str().unwrap().to_owned();
    let secret = EncodingKey::from_secret(public.as_bytes()).unwrap();
    let confused = encode(&header, &claims, &secret).unwrap();
    assert_eq!(invalid(authenticator.verify(&confused, false).await), "token validation failed");

    let valid = provider.token(json!({}));
    let unsigned = format!("{}.", valid.rsplit_once('.').unwrap().0);
    assert_eq!(invalid(authenticator.verify(&unsigned, false).await), "token validation failed");
    assert_eq!(invalid(authenticator.verify("not-a-jwt", false).await), "malformed token");
}

#[tokio::test]
async fn a_token_without_audience_is_accepted() {
    let provider = Provider::start().await;
    for aud in [json!(null), json!([]), json!(["other", "mnemosyne"])] {
        let token = provider.token(json!({"aud": aud}));
        assert!(provider.authenticator(&[]).verify(&token, false).await.is_ok());
    }
}

// -- key downloads -------------------------------------------------------------------

#[tokio::test]
async fn unknown_keys_cause_one_download_per_window() {
    let provider = Provider::start().await;
    let authenticator = provider.authenticator(&[]);
    for attempt in 0..25 {
        let token = sign(&KEY, &format!("attacker-{attempt}"), provider.claims(json!({})));
        assert_eq!(invalid(authenticator.verify(&token, false).await), "unknown signing key");
    }
    assert_eq!(calls(&provider.server, JWKS).await, 1);
    assert!(authenticator.verify(&provider.token(json!({})), false).await.is_ok());
}

#[tokio::test]
async fn an_outage_is_not_amplified() {
    let provider = Provider { server: MockServer::start().await };
    on(&provider.server, "GET", JWKS, ResponseTemplate::new(503)).await;
    let authenticator = provider.authenticator(&[]);
    let token = provider.token(json!({}));
    for _ in 0..10 {
        // Not an invalid token, which would make clients sign in again.
        assert!(is_unavailable(&authenticator.verify(&token, false).await));
    }
    assert_eq!(calls(&provider.server, JWKS).await, 1);
}

#[tokio::test]
async fn expired_keys_are_downloaded_again() {
    let provider = Provider::start().await;
    let authenticator = provider.authenticator(&[
        ("AUTH_JWKS_CACHE_TTL_SECONDS", "0"),
        ("AUTH_JWKS_MIN_REFRESH_SECONDS", "0"),
    ]);
    for _ in 0..2 {
        authenticator.verify(&provider.token(json!({})), false).await.unwrap();
    }
    assert_eq!(calls(&provider.server, JWKS).await, 2);
}

#[tokio::test]
async fn concurrent_first_requests_share_one_download() {
    let provider = Provider::start().await;
    let authenticator = Arc::new(provider.authenticator(&[]));
    let requests: Vec<_> = (0..8)
        .map(|_| {
            let (authenticator, token) = (authenticator.clone(), provider.token(json!({})));
            tokio::spawn(async move { authenticator.verify(&token, false).await })
        })
        .collect();
    for request in requests {
        assert!(request.await.unwrap().is_ok());
    }
    assert_eq!(calls(&provider.server, JWKS).await, 1);
}

#[tokio::test]
async fn keys_of_other_kinds_are_skipped() {
    let server = MockServer::start().await;
    let set = json!({"keys": [{"kty": "unknown", "kid": "x"}, {"kid": 5}, KEY.jwk("k1")]});
    on(&server, "GET", JWKS, answer(set)).await;
    let provider = Provider { server };
    assert!(provider.authenticator(&[]).verify(&provider.token(json!({})), false).await.is_ok());
}

// -- introspection --------------------------------------------------------------------

#[tokio::test]
async fn a_service_token_is_accepted_through_introspection() {
    // The shape of Pyloros service tokens: no entitlements, access by audience.
    let service = json!({
        "sub": "client:cyb_agent", "client_id": "cyb_agent", "type": "service",
        "aud": "mnemosyne", "entitlements": null,
    });
    let active = json!({
        "active": true, "sub": "client:cyb_agent", "client_id": "cyb_agent",
        "username": null, "scope": null, "entitlements": null, "is_admin": false,
        "token_type": "access_token", "aud": "mnemosyne",
    });
    let provider = Provider::start().await.introspects(active).await;
    let caller = provider.authenticator(&[]).verify(&provider.token(service), false).await.unwrap();
    assert_eq!(caller.subject, "client:cyb_agent");
    assert!(caller.can_access("cyb_product", "mnemosyne"));
    assert!(!caller.can_access("cyb_product", "another-service"));
    assert_eq!(calls(&provider.server, INTROSPECT).await, 1);
}

#[tokio::test]
async fn an_empty_entitlements_claim_is_final() {
    let provider = Provider::start().await;
    let token = provider.token(json!({"entitlements": []}));
    let caller = provider.authenticator(&[]).verify(&token, false).await.unwrap();
    assert!(!caller.can_access("mnemosyne", "mnemosyne"));
    assert_eq!(calls(&provider.server, INTROSPECT).await, 0);
}

#[tokio::test]
async fn a_revoked_administrator_is_refused_when_introspection_is_forced() {
    let provider = Provider::start().await.introspects(json!({"active": false})).await;
    let authenticator = provider.authenticator(&[]);
    let token = provider.token(json!({"is_admin": true}));
    assert!(authenticator.verify(&token, false).await.unwrap().is_admin);
    assert_eq!(invalid(authenticator.verify(&token, true).await), "token is not active");
}

#[tokio::test]
async fn introspection_mode_never_trusts_the_token_alone() {
    let provider = Provider::start().await.introspects(json!({"active": false})).await;
    let authenticator = provider.authenticator(&[("AUTH_VALIDATION_MODE", "introspect")]);
    let token = provider.token(json!({}));
    assert_eq!(invalid(authenticator.verify(&token, false).await), "token is not active");
    assert_eq!(calls(&provider.server, JWKS).await, 0);
}

#[tokio::test]
async fn the_service_token_is_reused_and_replaced_when_rejected() {
    let provider = Provider { server: MockServer::start().await };
    let (server, route) = (&provider.server, TOKEN);
    let service_token = |value: &str| answer(json!({"access_token": value, "expires_in": 900}));
    once(server, "POST", route, service_token("old")).await;
    on(server, "POST", route, service_token("new")).await;
    let active = || answer(json!({"active": true, "sub": "u"}));
    let introspect = |token: &str, value: &str| {
        Mock::given(path(INTROSPECT))
            .and(header("authorization", format!("Bearer {token}")))
            .and(body_string_contains(format!("token={value}")))
    };
    introspect("old", "first").respond_with(active()).mount(server).await;
    introspect("old", "second").respond_with(ResponseTemplate::new(401)).mount(server).await;
    introspect("new", "second").respond_with(active()).mount(server).await;

    let authenticator = provider.authenticator(&[("AUTH_VALIDATION_MODE", "introspect")]);
    for token in ["first", "first", "second", "second"] {
        assert_eq!(authenticator.verify(token, true).await.unwrap().subject, "u");
    }
    assert_eq!(calls(server, TOKEN).await, 2);
}

#[tokio::test]
async fn an_unusable_provider_is_reported_as_unavailable() {
    let provider = Provider::start().await;
    on(&provider.server, "POST", INTROSPECT, ResponseTemplate::new(500)).await;
    let token = provider.token(json!({}));
    assert!(is_unavailable(&provider.authenticator(&[]).verify(&token, true).await));

    let unreachable = [("CYBERDYNEAUTH_ISSUER", "http://127.0.0.1:1")];
    let authenticator = provider.authenticator(&unreachable);
    for force_introspection in [true, false] {
        assert!(is_unavailable(&authenticator.verify(&token, force_introspection).await));
    }
}

// -- API keys -------------------------------------------------------------------------

struct NoTokens;

#[async_trait::async_trait]
impl Authenticator for NoTokens {
    async fn verify(&self, token: &str, _: bool) -> Result<CallerIdentity, AuthError> {
        Ok(CallerIdentity { subject: format!("token:{token}"), ..Default::default() })
    }
}

/// Stores a key with `change` applied and presents it.
async fn present_key(change: impl FnOnce(&mut ApiKey)) -> Result<CallerIdentity, AuthError> {
    let store = TestApp::default().store;
    let secret = api_keys::generate();
    let mut key = ApiKey {
        id: Uuid::nil(),
        label: "agent".to_owned(),
        prefix: api_keys::display_prefix(&secret).to_owned(),
        key_hash: api_keys::hash(&secret),
        created_by: "admin-1".to_owned(),
        created_at: days_ago(1),
        expires_at: None,
        revoked: false,
        allowed_organizations: None,
    };
    change(&mut key);
    store.save(&key).await.unwrap();
    let authenticator = ApiKeyAuthenticator::new(store, Arc::new(NoTokens), "product".to_owned());
    authenticator.verify(&secret, true).await
}

#[tokio::test]
async fn an_api_key_can_only_read() {
    let caller = present_key(|key| key.expires_at = Some(days_ago(-30))).await.unwrap();
    assert!(caller.can_access("product", "other"));
    assert!(!caller.can_access("mnemosyne", "other"));
    assert!(caller.is_read_only && !caller.is_admin);
    assert_eq!(caller.subject, format!("apikey:{}", Uuid::nil()));
    assert_eq!(caller.username.as_deref(), Some("agent"));
    assert_eq!(caller.allowed_organizations("product"), None);
}

#[tokio::test]
async fn an_api_key_is_limited_to_its_organizations() {
    let organizations = Some(vec!["CyberDyne".to_owned(), "aminitech".to_owned()]);
    let caller = present_key(|key| key.allowed_organizations = organizations).await.unwrap();
    assert!(caller.can_access("product", "other"));
    let allowed = ["aminitech".to_owned(), "cyberdyne".to_owned()].into();
    assert_eq!(caller.allowed_organizations("product"), Some(allowed));
}

#[tokio::test]
async fn unusable_api_keys_are_refused_alike() {
    let changes: [fn(&mut ApiKey); 3] = [
        |key| key.expires_at = Some(days_ago(1)),
        |key| key.revoked = true,
        |key| key.key_hash = "of another key".to_owned(),
    ];
    for change in changes {
        assert_eq!(invalid(present_key(change).await), "invalid or expired API key");
    }
}

#[tokio::test]
async fn other_credentials_go_to_the_next_authenticator() {
    let store = TestApp::default().store;
    let authenticator = ApiKeyAuthenticator::new(store, Arc::new(NoTokens), "product".to_owned());
    let caller = authenticator.verify("eyJ.a.b", false).await.unwrap();
    assert_eq!(caller.subject, "token:eyJ.a.b");
}

#[tokio::test]
async fn an_active_token_for_another_service_is_refused() {
    let active = json!({
        "active": true, "sub": "boss", "is_admin": true, "aud": "some-other-service",
        "entitlements": ["mnemosyne"],
    });
    let provider = Provider::start().await.introspects(active).await;
    let foreign = provider.token(json!({ "aud": "some-other-service", "is_admin": true }));
    let authenticator = provider.authenticator(&[]);
    for token in [foreign.as_str(), "an-opaque-refresh-token"] {
        invalid(authenticator.verify(token, true).await);
    }
    assert_eq!(calls(&provider.server, INTROSPECT).await, 0, "made-up tokens cause no requests");

    let authenticator = provider.authenticator(&[("AUTH_VALIDATION_MODE", "introspect")]);
    let refusal = invalid(authenticator.verify(&foreign, false).await);
    assert_eq!(refusal, "token is for another service");
}
