//! Sign-in of MCP clients, against a real database and a pretended identity provider.

use std::collections::HashMap;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use mnemosyne_postgres::PgOAuthStore;
use mnemosyne_server::config::Settings;
use mnemosyne_server::mcp::OAuth;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use url::{Url, form_urlencoded};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::{Mcp, Reply, post};

const BASE: &str = "https://mcp.example.ai";
const REDIRECT: &str = "https://claude.ai/api/mcp/auth_callback";
const VERIFIER: &str = "a-verifier-that-only-the-client-knows-0123456789";
const KEY: &str = "MDEyMzQ1Njc4OTAxMjM0NTY3ODkwMTIzNDU2Nzg5MDE=";
const CALLBACK: &str = "/auth/callback";

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
}

/// Mnemosyne with OAuth, and its identity provider.
struct World {
    mcp: Mcp,
    provider: MockServer,
    pool: PgPool,
}

/// Cookies of one browser.
#[derive(Default)]
struct Browser(Option<String>);

impl World {
    async fn new(pool: PgPool) -> Self {
        let provider = MockServer::start().await;
        let (authorize, token) =
            (format!("{}/authorize", provider.uri()), format!("{}/token", provider.uri()));
        let variables = [
            ("FASTMCP_HTTP_ALLOWED_HOSTS", r#"["mcp.example.ai"]"#),
            ("MCP_OAUTH_ENABLED", "true"),
            ("MCP_OAUTH_PUBLIC_BASE_URL", BASE),
            ("MCP_OAUTH_CLIENT_ID", "mnemosyne-mcp"),
            ("MCP_OAUTH_CLIENT_SECRET", "upstream secret"),
            ("MCP_OAUTH_AUTHORIZE_URL", &authorize),
            ("MCP_OAUTH_TOKEN_URL", &token),
            ("TOKEN_ENCRYPTION_KEY", KEY),
        ];
        let store = PgOAuthStore::new(pool.clone());
        let mcp = Mcp::build(&variables, |settings| {
            settings.validate().unwrap();
            OAuth::new(store, mnemosyne_server::http::client().unwrap(), settings).unwrap()
        });
        let world = Self { mcp, provider, pool };
        world.provider_answers(200, tokens("user", "upstream-refresh-1")).await;
        world
    }

    /// Replaces the earlier answer.
    async fn provider_answers(&self, status: u16, body: Value) {
        self.provider.reset().await;
        let answer = ResponseTemplate::new(status).set_body_json(body);
        Mock::given(method("POST")).respond_with(answer).mount(&self.provider).await;
    }

    /// The forms that the identity provider received since its answer was set.
    async fn provider_received(&self) -> Vec<HashMap<String, String>> {
        let requests = self.provider.received_requests().await.unwrap();
        requests.iter().map(|r| form_urlencoded::parse(&r.body).into_owned().collect()).collect()
    }

    async fn get(&self, browser: &mut Browser, url: &str) -> Reply {
        self.browse(browser, Request::get(url).body(Body::empty()).unwrap()).await
    }

    async fn submit(&self, browser: &mut Browser, path: &str, form: &[(&str, &str)]) -> Reply {
        self.browse(browser, form_request(path, form)).await
    }

    async fn browse(&self, browser: &mut Browser, mut request: Request<Body>) -> Reply {
        if let Some(cookie) = &browser.0 {
            request.headers_mut().insert("cookie", cookie.parse().unwrap());
        }
        let reply = self.mcp.send(request).await;
        if let Some(cookie) = reply.headers.get("set-cookie") {
            browser.0 = Some(cookie.to_str().unwrap().split(';').next().unwrap().to_owned());
        }
        reply
    }

    async fn register(&self, body: Value) -> Reply {
        let request = Request::post("/register").body(Body::from(body.to_string())).unwrap();
        self.mcp.send(request).await
    }

    async fn client(&self) -> String {
        let reply = self.register(json!({ "client_name": "Claude", "redirect_uris": [REDIRECT] }));
        let reply = reply.await;
        assert_eq!(reply.status, 201, "{}", reply.text);
        reply.json()["client_id"].as_str().unwrap().to_owned()
    }

    /// Open the consent page. Returns the state of the sign-in.
    async fn start(&self, browser: &mut Browser, client: &str) -> String {
        let reply = self.get(browser, &authorize_url(client, &[])).await;
        assert_eq!(reply.status, 200, "{}", reply.text);
        state_of(&reply)
    }

    /// Allow access. Returns the URL at the identity provider.
    async fn allow(&self, browser: &mut Browser, state: &str) -> Url {
        let form = [("state", state), ("decision", "allow")];
        self.submit(browser, "/consent", &form).await.location()
    }

    /// Everything a user does. Returns the code.
    async fn sign_in(&self, client: &str) -> String {
        let mut browser = Browser::default();
        let state = self.start(&mut browser, client).await;
        self.allow(&mut browser, &state).await;
        let back = format!("{CALLBACK}?code=upstream-code&state={state}");
        let location = self.get(&mut browser, &back).await.location();
        assert!(location.as_str().starts_with(REDIRECT), "{location}");
        assert_eq!(query(&location)["state"], "client state");
        query(&location)["code"].clone()
    }

    async fn token(&self, form: &[(&str, &str)]) -> Reply {
        self.mcp.send(form_request("/token", form)).await
    }

    async fn exchange(&self, client: &str, code: &str) -> Reply {
        self.token(&code_form(client, code)).await
    }

    async fn refresh(&self, client: &str, token: &str) -> Reply {
        let grant = ("grant_type", "refresh_token");
        self.token(&[grant, ("client_id", client), ("refresh_token", token)]).await
    }

    /// The access and refresh token of a new session.
    async fn session(&self, client: &str) -> (String, String) {
        let code = self.sign_in(client).await;
        self.exchange(client, &code).await.tokens()
    }

    /// The status of a request to the MCP server.
    async fn status(&self, token: &str) -> StatusCode {
        let mut request = post(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        let value = format!("Bearer {token}").parse().unwrap();
        request.headers_mut().insert("authorization", value);
        self.mcp.send(request).await.status
    }

    /// Pretend that time has passed.
    async fn execute(&self, sql: &'static str) {
        assert!(sqlx::query(sql).execute(&self.pool).await.unwrap().rows_affected() > 0);
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap()
    }

    fn location(&self) -> Url {
        assert_eq!(self.status, 303, "{}", self.text);
        Url::parse(self.headers["location"].to_str().unwrap()).unwrap()
    }

    fn tokens(&self) -> (String, String) {
        assert_eq!(self.status, 200, "{}", self.text);
        let text = |name: &str| self.json()[name].as_str().unwrap().to_owned();
        (text("access_token"), text("refresh_token"))
    }

    fn assert_error(&self, status: u16, code: &str) {
        assert_eq!((self.status.as_u16(), &self.json()["error"]), (status, &json!(code)));
    }
}

fn tokens(access: &str, refresh: &str) -> Value {
    json!({ "access_token": access, "refresh_token": refresh, "expires_in": 900 })
}

fn form_request(path: &str, form: &[(&str, &str)]) -> Request<Body> {
    let body = form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
    Request::post(path)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap()
}

fn code_form<'a>(client: &'a str, code: &'a str) -> [(&'a str, &'a str); 5] {
    [
        ("grant_type", "authorization_code"),
        ("client_id", client),
        ("code", code),
        ("code_verifier", VERIFIER),
        ("redirect_uri", REDIRECT),
    ]
}

/// The request of a client, with changes. An empty value removes a parameter.
fn authorize_url(client: &str, changes: &[(&str, &str)]) -> String {
    let challenge = challenge(VERIFIER);
    let mut parameters = vec![
        ("response_type", "code"),
        ("client_id", client),
        ("redirect_uri", REDIRECT),
        ("state", "client state"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ];
    for (name, value) in changes {
        parameters.retain(|(existing, _)| existing != name);
        if !value.is_empty() {
            parameters.push((name, value));
        }
    }
    let query = form_urlencoded::Serializer::new(String::new()).extend_pairs(parameters).finish();
    format!("/authorize?{query}")
}

fn state_of(page: &Reply) -> String {
    let (_, rest) = page.text.split_once(r#"name="state" value=""#).unwrap();
    rest.split('"').next().unwrap().to_owned()
}

fn query(url: &Url) -> HashMap<String, String> {
    url.query_pairs().into_owned().collect()
}

// -- the whole flow --

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_client_registers_signs_in_and_calls_a_tool(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;

    let mut browser = Browser::default();
    let state = world.start(&mut browser, &client).await;
    let upstream = world.allow(&mut browser, &state).await;
    assert!(upstream.as_str().starts_with(&world.provider.uri()));
    let sent = query(&upstream);
    assert_eq!(sent["client_id"], "mnemosyne-mcp");
    assert_eq!(sent["redirect_uri"], "https://mcp.example.ai/auth/callback");
    assert_eq!(sent["scope"], "openid profile email offline_access");
    assert_eq!(sent["code_challenge_method"], "S256");
    assert!(!sent.contains_key("resource"));

    let back = format!("{CALLBACK}?code=upstream-code&state={}", sent["state"]);
    let location = world.get(&mut browser, &back).await.location();
    let received = world.provider_received().await.remove(0);
    assert_eq!(received["code"], "upstream-code");
    assert_eq!(received["client_secret"], "upstream secret");
    assert_eq!(challenge(&received["code_verifier"]), sent["code_challenge"]);

    let reply = world.exchange(&client, &query(&location)["code"]).await;
    assert_eq!(reply.headers["cache-control"], "no-store");
    let answer = reply.json();
    assert_eq!(answer["token_type"], "Bearer");
    assert_eq!(answer["scope"], "openid profile email offline_access");
    assert!((890..=900).contains(&answer["expires_in"].as_i64().unwrap()), "{answer}");
    let (access, _) = reply.tokens();
    let result = world.mcp.call(Some(&access), "mnemosyne_list_repositories", json!({})).await;
    assert_eq!(result["isError"], false, "{result}");
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn secrets_are_not_stored_in_clear(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    world.provider_answers(200, tokens("user", "upstream-refresh-1")).await;
    let mut browser = Browser::default();
    let state = world.start(&mut browser, &client).await;
    let (access, refresh) = world.session(&client).await;
    let stored: String = sqlx::query_scalar(
        "SELECT concat(
             (SELECT string_agg(row_to_json(t)::text, '') FROM oauth_sign_ins t),
             (SELECT string_agg(row_to_json(t)::text, '') FROM oauth_grants t),
             (SELECT string_agg(row_to_json(t)::text, '') FROM oauth_tokens t),
             (SELECT string_agg(encode(encrypted_refresh_token, 'escape'), '') FROM oauth_grants))",
    )
    .fetch_one(&world.pool)
    .await
    .unwrap();
    let cookie = browser.0.unwrap();
    let cookie = cookie.split_once('=').unwrap().1;
    for secret in [&access, &refresh, &state, cookie, "upstream-refresh-1", "upstream secret"] {
        let hex: String = secret.bytes().map(|byte| format!("{byte:02x}")).collect();
        assert!(!stored.contains(secret) && !stored.contains(&hex), "{secret}");
    }
}

// -- metadata and the MCP endpoint --

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn clients_learn_how_to_sign_in(pool: PgPool) {
    let world = World::new(pool).await;
    let reply = world.mcp.send(post(&json!({}))).await;
    assert_eq!(reply.status, 401);
    let metadata = "https://mcp.example.ai/.well-known/oauth-protected-resource/mcp";
    let expected = format!(r#"Bearer resource_metadata="{metadata}""#);
    assert_eq!(reply.headers["www-authenticate"], expected.as_str());

    let mut browser = Browser::default();
    for path in ["/.well-known/oauth-protected-resource", &metadata[BASE.len()..]] {
        let resource = world.get(&mut browser, path).await.json();
        assert_eq!(resource["resource"], "https://mcp.example.ai/mcp");
        assert_eq!(resource["authorization_servers"], json!(["https://mcp.example.ai/"]));
    }
    let path = "/.well-known/oauth-authorization-server";
    let server = world.get(&mut browser, path).await.json();
    assert_eq!(server["issuer"], "https://mcp.example.ai/");
    assert_eq!(server["registration_endpoint"], "https://mcp.example.ai/register");
    assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn other_credentials_keep_working(pool: PgPool) {
    let world = World::new(pool).await;
    assert_eq!(world.status("user").await, 200);
    assert_eq!(world.status("auth-down").await, 503);
    for unknown in ["bogus", "mnemo_at_bogus"] {
        assert_eq!(world.status(unknown).await, 401, "{unknown}");
    }
    let tables = world.mcp.test.store.tables();
    assert!(tables.audit.iter().all(|entry| entry.operation == "mcp.auth"));
    assert_eq!(tables.audit.len(), 2);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_user_without_the_entitlement_is_told_so(pool: PgPool) {
    let world = World::new(pool).await;
    world.provider_answers(200, tokens("unentitled", "r")).await;
    let client = world.client().await;
    let (access, _) = world.session(&client).await;
    let message = world.mcp.fails(Some(&access), "mnemosyne_list_repositories", json!({})).await;
    assert_eq!(message, "missing_entitlement: caller lacks the 'mnemosyne' entitlement");
}

#[tokio::test]
async fn nothing_is_served_when_it_is_disabled() {
    let mcp = Mcp::new();
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-authorization-server",
        "/authorize",
        "/consent",
        "/register",
        "/token",
        "/revoke",
        CALLBACK,
    ] {
        let request = Request::get(path).body(Body::empty()).unwrap();
        assert_eq!(mcp.send(request).await.status, 404, "{path}");
    }
}

#[test]
fn incomplete_settings_are_refused_at_startup() {
    let complete = [
        ("MCP_OAUTH_ENABLED", "true"),
        ("MCP_OAUTH_PUBLIC_BASE_URL", BASE),
        ("MCP_OAUTH_CLIENT_ID", "id"),
        ("MCP_OAUTH_CLIENT_SECRET", "secret"),
        ("TOKEN_ENCRYPTION_KEY", KEY),
        ("APP_ENV", "staging"),
        // An address, because some CI runners resolve the name to a proxy on loopback.
        ("GITHUB_API_BASE_URL", "https://140.82.112.6"),
    ];
    let validate = |changed: &str, value: &str| {
        let values = complete.iter().map(|(name, original)| {
            ((*name).to_owned(), if *name == changed { value } else { original }.to_owned())
        });
        Settings::from_values(values.collect()).unwrap().validate()
    };
    validate("", "").unwrap();
    for (name, _) in &complete[1..5] {
        assert!(validate(name, " ").unwrap_err().to_string().contains(name), "{name}");
    }
    assert!(validate("MCP_OAUTH_PUBLIC_BASE_URL", "http://mcp.example.ai").is_err());
}

// -- registration --

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn registrations_are_checked(pool: PgPool) {
    let world = World::new(pool).await;
    let accepted = json!({
        "redirect_uris": ["http://localhost:1234/callback", "cursor://mcp/callback"],
        "token_endpoint_auth_method": "client_secret_post",
        "scope": "openid", "logo_uri": "https://example.com/logo.png",
    });
    let reply = world.register(accepted).await;
    assert_eq!(reply.status, 201);
    assert_eq!(reply.headers["access-control-allow-origin"], "*");
    let client = reply.json();
    assert_eq!(client["token_endpoint_auth_method"], "none");
    assert_eq!(client["scope"], "openid");
    assert!(client.get("client_secret").is_none());

    let invalid = "invalid_client_metadata";
    for (body, error) in [
        (json!({}), invalid),
        (json!({ "redirect_uris": [] }), invalid),
        (json!({ "redirect_uris": vec![REDIRECT; 21] }), invalid),
        (json!({ "redirect_uris": [REDIRECT], "scope": "openid admin" }), invalid),
        (json!({ "redirect_uris": [REDIRECT], "grant_types": ["implicit"] }), invalid),
        (json!({ "redirect_uris": [REDIRECT], "response_types": ["token"] }), invalid),
        (json!({ "redirect_uris": [REDIRECT], "client_name": "x".repeat(201) }), invalid),
        (json!({ "redirect_uris": [REDIRECT, "javascript:alert(1)"] }), "invalid_redirect_uri"),
        (json!({ "redirect_uris": ["http://example.com/"] }), "invalid_redirect_uri"),
    ] {
        world.register(body).await.assert_error(400, error);
    }
    let huge = json!({ "redirect_uris": [REDIRECT], "logo_uri": "x".repeat(40_000) });
    assert_eq!(world.register(huge).await.status, 413);
    assert_eq!(world.count("SELECT count(*) FROM oauth_clients").await, 1);
}

// -- consent --

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn the_consent_page_shows_who_asks_and_cannot_be_framed(pool: PgPool) {
    let world = World::new(pool).await;
    let name = "<script>alert('x')</script>\" & co";
    let client = world.register(json!({ "client_name": name, "redirect_uris": [REDIRECT] })).await;
    let client = client.json()["client_id"].as_str().unwrap().to_owned();
    let mut browser = Browser::default();
    let page = world.get(&mut browser, &authorize_url(&client, &[])).await;
    assert!(page.text.contains(REDIRECT));
    assert!(!page.text.contains("<script"), "{}", page.text);
    assert!(page.text.contains("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt;&quot; &amp; co"));
    let policy = page.headers["content-security-policy"].to_str().unwrap();
    assert!(policy.contains("default-src 'none'") && policy.contains("frame-ancestors 'none'"));
    assert_eq!(page.headers["x-frame-options"], "DENY");
    let cookie = page.headers["set-cookie"].to_str().unwrap();
    assert!(cookie.starts_with("__Host-"), "{cookie}");
    for attribute in ["; Path=/", "; HttpOnly", "; Secure", "; SameSite=Lax"] {
        assert!(cookie.contains(attribute), "{cookie}");
    }
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_user_can_decline(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let mut browser = Browser::default();
    let state = world.start(&mut browser, &client).await;
    let form = [("state", state.as_str()), ("decision", "deny")];
    let answer = query(&world.submit(&mut browser, "/consent", &form).await.location());
    assert_eq!(
        (answer["error"].as_str(), answer["state"].as_str()),
        ("access_denied", "client state")
    );
    // It cannot be allowed afterwards.
    let form = [("state", state.as_str()), ("decision", "allow")];
    assert_eq!(world.submit(&mut browser, "/consent", &form).await.status, 400);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn only_the_browser_that_started_a_sign_in_continues_it(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let (mut attacker, mut victim) = (Browser::default(), Browser::default());
    world.start(&mut victim, &client).await; // The victim has a cookie of an own sign-in.
    let state = world.start(&mut attacker, &client).await;
    let consent = [("state", state.as_str()), ("decision", "allow")];
    let callback = format!("{CALLBACK}?code=c&state={state}");

    // The attacker's form, submitted by the victim's browser.
    assert_eq!(world.submit(&mut victim, "/consent", &consent).await.status, 400);
    assert_eq!(world.submit(&mut Browser::default(), "/consent", &consent).await.status, 400);
    // Without consent there is no callback.
    assert_eq!(world.get(&mut attacker, &callback).await.status, 400);
    // The attacker consents and sends the victim to the identity provider.
    world.allow(&mut attacker, &state).await;
    assert_eq!(world.get(&mut victim, &callback).await.status, 400);
    assert_eq!(world.get(&mut Browser::default(), &callback).await.status, 400);
    assert!(world.provider_received().await.is_empty());
    assert_eq!(world.count("SELECT count(*) FROM oauth_grants").await, 0);
    // The sign-in is still good in its own browser, once.
    assert_eq!(world.get(&mut attacker, &callback).await.status, 303);
    assert_eq!(world.get(&mut attacker, &callback).await.status, 400);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn one_browser_can_connect_two_clients_at_once(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let mut browser = Browser::default();
    let first = world.start(&mut browser, &client).await;
    let second = world.start(&mut browser, &client).await;
    for state in [first, second] {
        world.allow(&mut browser, &state).await;
        let callback = format!("{CALLBACK}?code=c&state={state}");
        assert_eq!(world.get(&mut browser, &callback).await.status, 303);
    }
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_sign_in_expires(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let mut browser = Browser::default();
    let state = world.start(&mut browser, &client).await;
    world.execute("UPDATE oauth_sign_ins SET expires_at = now()").await;
    let form = [("state", state.as_str()), ("decision", "allow")];
    assert_eq!(world.submit(&mut browser, "/consent", &form).await.status, 400);
}

// -- authorization requests --

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn users_are_never_sent_to_an_unknown_address(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let other = uuid::Uuid::new_v4().to_string();
    for changes in [
        [("client_id", "bogus")],
        [("client_id", other.as_str())],
        [("client_id", "mnemosyne-mcp")],
        [("redirect_uri", "https://evil.example/callback")],
        [("redirect_uri", "https://claude.ai@evil.example/api/mcp/auth_callback")],
    ] {
        let url = authorize_url(&client, &changes);
        let reply = world.get(&mut Browser::default(), &url).await;
        assert_eq!(reply.status, 400, "{changes:?}");
        assert!(!reply.headers.contains_key("location"));
    }
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn mistakes_of_a_client_do_not_send_the_user_anywhere(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let plain = challenge(VERIFIER);
    for (changes, error) in [
        ([("response_type", "token")], "response_type must be code"),
        ([("code_challenge", "")], "a code_challenge with the method S256 is required"),
        ([("code_challenge", "short")], "a code_challenge with the method S256 is required"),
        ([("code_challenge_method", "")], "a code_challenge with the method S256 is required"),
        ([("code_challenge_method", "plain")], "a code_challenge with the method S256 is required"),
        ([("scope", "openid admin")], "is not allowed"),
        ([("resource", "https://other.example/mcp")], "resource is not this server"),
        ([("resource", "https://mcp.example.ai.evil.example/mcp")], "resource is not this server"),
    ] {
        let reply = world.get(&mut Browser::default(), &authorize_url(&client, &changes)).await;
        assert_eq!(reply.status, 400, "{changes:?}");
        assert!(!reply.headers.contains_key("location") && reply.text.contains(error), "{error}");
    }
    for resource in ["https://mcp.example.ai/mcp", "https://mcp.example.ai/mcp/?x=1", BASE] {
        let changes = [("resource", resource), ("code_challenge", plain.as_str())];
        let reply = world.get(&mut Browser::default(), &authorize_url(&client, &changes)).await;
        assert_eq!(reply.status, 200, "{resource}");
    }
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn failures_of_the_identity_provider_reach_the_client(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let finish = async |answer: &str| {
        let mut browser = Browser::default();
        let state = world.start(&mut browser, &client).await;
        world.allow(&mut browser, &state).await;
        let back = format!("{CALLBACK}?{answer}&state={state}");
        query(&world.get(&mut browser, &back).await.location())
    };
    assert_eq!(finish("error=access_denied").await["error"], "access_denied");
    world.provider_answers(400, json!({ "error": "invalid_grant" })).await;
    assert_eq!(finish("code=c").await["error"], "access_denied");
    world.provider_answers(401, json!({ "error": "invalid_client" })).await;
    assert_eq!(finish("code=c").await["error"], "temporarily_unavailable");
    world.provider_answers(502, json!("bad gateway")).await;
    assert_eq!(finish("code=c").await["error"], "temporarily_unavailable");
}

// -- codes --

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_code_needs_its_client_verifier_and_address(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let other = world.client().await;
    for (name, value, status, error) in [
        ("code_verifier", "another-verifier", 400, "invalid_grant"),
        ("code_verifier", "", 400, "invalid_request"),
        ("redirect_uri", "https://claude.ai/other", 400, "invalid_grant"),
        ("client_id", other.as_str(), 400, "invalid_grant"),
        ("client_id", "bogus", 401, "invalid_client"),
        ("code", "bogus", 400, "invalid_grant"),
        ("grant_type", "password", 400, "unsupported_grant_type"),
    ] {
        let code = world.sign_in(&client).await;
        let form = code_form(&client, &code).map(|(n, v)| (n, if n == name { value } else { v }));
        world.token(&form).await.assert_error(status, error);
    }
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_code_works_once_even_when_sent_twice_at_once(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let code = world.sign_in(&client).await;
    let replies = tokio::join!(
        world.exchange(&client, &code),
        world.exchange(&client, &code),
        world.exchange(&client, &code),
    );
    let statuses = [replies.0.status, replies.1.status, replies.2.status];
    assert_eq!(statuses.iter().filter(|status| **status == 200).count(), 1, "{statuses:?}");

    let code = world.sign_in(&client).await;
    world.execute("UPDATE oauth_tokens SET expires_at = now() WHERE kind = 'code'").await;
    world.exchange(&client, &code).await.assert_error(400, "invalid_grant");
}

// -- refreshing --

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn refreshing_replaces_the_tokens(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let (_, first) = world.session(&client).await;

    world.provider_answers(200, tokens("read-only", "upstream-refresh-2")).await;
    let (access, second) = world.refresh(&client, &first).await.tokens();
    assert_eq!(world.provider_received().await[0]["refresh_token"], "upstream-refresh-1");
    assert_ne!(first, second);
    // The new token of the identity provider is used.
    let write = json!({ "memory_id": "x" });
    let message = world.mcp.fails(Some(&access), "mnemosyne_forget", write).await;
    assert!(message.starts_with("forbidden"), "{message}");

    // It may keep its refresh token.
    let same = json!({ "access_token": "user", "expires_in": 900, "scope": "openid" });
    world.provider_answers(200, same).await;
    let reply = world.refresh(&client, &second).await;
    assert_eq!(world.provider_received().await[0]["refresh_token"], "upstream-refresh-2");
    assert_eq!(reply.json()["scope"], "openid");
    world.refresh(&client, &reply.tokens().1).await.tokens();
    assert_eq!(world.provider_received().await[1]["refresh_token"], "upstream-refresh-2");
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_stolen_refresh_token_ends_the_session(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let (_, first) = world.session(&client).await;
    let (access, second) = world.refresh(&client, &first).await.tokens();

    // A request that is repeated at once is refused without consequences.
    world.refresh(&client, &first).await.assert_error(400, "invalid_grant");
    assert_eq!(world.status(&access).await, 200);

    world.execute("UPDATE oauth_tokens SET used_at = now() - interval '2 minutes' WHERE used_at IS NOT NULL").await;
    world.refresh(&client, &first).await.assert_error(400, "invalid_grant");
    assert_eq!(world.status(&access).await, 401);
    world.refresh(&client, &second).await.assert_error(400, "invalid_grant");
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_refresh_token_belongs_to_its_client_and_kind(pool: PgPool) {
    let world = World::new(pool).await;
    let (client, other) = (world.client().await, world.client().await);
    let (access, refresh) = world.session(&client).await;
    world.refresh(&other, &refresh).await.assert_error(400, "invalid_grant");
    world.refresh(&client, &access).await.assert_error(400, "invalid_grant");
    assert_eq!(world.status(&refresh).await, 401);
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", client.as_str()),
        ("refresh_token", refresh.as_str()),
        ("scope", "openid admin"),
    ];
    world.token(&form).await.assert_error(400, "invalid_scope");
    world.refresh(&client, &refresh).await.tokens(); // Still good.
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn an_outage_does_not_end_the_session_but_the_identity_provider_can(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let (access, refresh) = world.session(&client).await;
    world.provider_answers(503, json!({})).await;
    world.refresh(&client, &refresh).await.assert_error(503, "temporarily_unavailable");
    world.refresh(&client, &refresh).await.assert_error(503, "temporarily_unavailable");
    assert_eq!(world.status(&access).await, 200);

    world.provider_answers(400, json!({ "error": "invalid_grant" })).await;
    world.refresh(&client, &refresh).await.assert_error(400, "invalid_grant");
    assert_eq!(world.status(&access).await, 401);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_session_without_an_upstream_refresh_token_only_expires(pool: PgPool) {
    let world = World::new(pool).await;
    world.provider_answers(200, json!({ "access_token": "user" })).await;
    let client = world.client().await;
    let code = world.sign_in(&client).await;
    let answer = world.exchange(&client, &code).await.json();
    assert!(answer.get("refresh_token").is_none());
    let access = answer["access_token"].as_str().unwrap();
    assert_eq!(world.status(access).await, 200);
    world.execute("UPDATE oauth_tokens SET expires_at = now() WHERE kind = 'access'").await;
    assert_eq!(world.status(access).await, 401);
}

// -- end of a session --

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn revoking_any_token_ends_the_session(pool: PgPool) {
    let world = World::new(pool).await;
    let (client, other) = (world.client().await, world.client().await);
    let revoke = async |client: &str, token: &str| {
        let form = [("client_id", client), ("token", token)];
        world.mcp.send(form_request("/revoke", &form)).await.status
    };
    for index in 0..2 {
        let (access, refresh) = world.session(&client).await;
        let token = [&access, &refresh][index];
        assert_eq!(revoke(&client, "unknown").await, 200);
        assert_eq!(revoke(&other, token).await, 200);
        assert_eq!(world.status(&access).await, 200, "another client cannot revoke it");
        assert_eq!(revoke(&client, token).await, 200);
        assert_eq!(world.status(&access).await, 401);
        world.refresh(&client, &refresh).await.assert_error(400, "invalid_grant");
    }
    assert_eq!(revoke("bogus", "x").await, 401);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn what_has_expired_is_deleted(pool: PgPool) {
    let world = World::new(pool).await;
    let (used, unused, starting) =
        (world.client().await, world.client().await, world.client().await);
    world.session(&used).await;
    world.start(&mut Browser::default(), &used).await;
    world.execute("UPDATE oauth_sign_ins SET expires_at = now()").await;
    world.execute("UPDATE oauth_tokens SET expires_at = now()").await;
    world.execute("UPDATE oauth_clients SET created_at = now() - interval '25 hours'").await;
    world.start(&mut Browser::default(), &starting).await;
    PgOAuthStore::new(world.pool.clone()).delete_expired().await.unwrap();
    assert_eq!(world.count("SELECT count(*) FROM oauth_sign_ins").await, 1);
    assert_eq!(world.count("SELECT count(*) FROM oauth_tokens").await, 0);
    assert_eq!(world.count("SELECT count(*) FROM oauth_grants").await, 0);
    assert_eq!(world.count("SELECT count(*) FROM oauth_clients").await, 2);
    let reply = world.get(&mut Browser::default(), &authorize_url(&unused, &[])).await;
    assert_eq!(reply.status, 400);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn anonymous_requests_are_limited(pool: PgPool) {
    let world = World::new(pool).await;
    let client = world.client().await;
    let registration = json!({ "redirect_uris": [REDIRECT] });
    let mut accepted = 0;
    for _ in 0..30 {
        accepted += u32::from(world.register(registration.clone()).await.status == 201);
    }
    assert_eq!(accepted, 19, "20 per minute with the first");

    let url = authorize_url(&client, &[]);
    let mut accepted = 0;
    for _ in 0..130 {
        accepted += u32::from(world.get(&mut Browser::default(), &url).await.status == 200);
    }
    assert_eq!(accepted, 120);

    for token in 0..130 {
        assert_eq!(world.status(&format!("bogus-{token}")).await, 401);
    }
    assert_eq!(world.mcp.test.store.tables().audit.len(), 120);
}
