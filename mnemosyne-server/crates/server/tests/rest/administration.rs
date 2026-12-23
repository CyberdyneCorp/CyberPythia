use axum::body::Body;
use axum::http::{Method, Request};
use chrono::DateTime;
use mnemosyne_core::domain::entities::{SyncJob, SyncRun};
use mnemosyne_core::domain::enums::{IndexingMode, SyncStep};
use mnemosyne_core::testing::{repository, repository_data};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ADMIN, Api, NO_TOKEN, Reply, USER};

const CONNECT: &str = "/api/v1/github/connect";
const CONNECTIONS: &str = "/api/v1/github/connections";
const API_KEYS: &str = "/api/v1/api-keys";

async fn connect(api: &Api) -> Value {
    api.post(ADMIN, CONNECT, json!({ "token": "ghp_secret_ab12" })).await.ok(201)
}

fn audit(operation: &str, target: &str) -> (String, Option<String>, String) {
    (operation.to_owned(), Some(target.to_owned()), "ok".to_owned())
}

// -- health ------------------------------------------------------------------------------

#[tokio::test]
async fn the_public_health_check_names_no_component() {
    let body = Api::new().get(NO_TOKEN, "/api/v1/health").await.ok(200);
    assert_eq!(body, json!({ "status": "degraded" }));
    let healthy = Api::build(&[], Vec::new());
    let body = healthy.get(NO_TOKEN, "/api/v1/health").await.ok(200);
    assert_eq!(body, json!({ "status": "ok" }));
}

#[tokio::test]
async fn administrators_see_which_component_fails() {
    let body = Api::new().get(ADMIN, "/api/v1/admin/health").await.ok(200);
    let checks = json!({ "database": "ok", "object_storage": "error" });
    assert_eq!(body, json!({ "status": "degraded", "checks": checks }));
}

// -- connections -----------------------------------------------------------------------------

#[tokio::test]
async fn connecting_never_returns_the_credential() {
    let api = Api::new();
    let reply = api.post(ADMIN, CONNECT, json!({ "token": "ghp_secret_ab12" })).await;
    assert!(!reply.text.contains("ghp_secret"));
    let connection = reply.ok(201);
    assert_eq!(connection["owner"], "cyberdyne");
    assert_eq!(connection["token_hint"], "ab12");
    assert_eq!(connection["kind"], "pat");
    assert_eq!(api.last_audit(), audit("github.connect", "cyberdyne"));
}

#[tokio::test]
async fn credentials_github_refuses_are_reported() {
    let api = Api::new();
    api.test.github.script().unauthorized = true;
    let body = json!({ "token": "ghp_bad_bad1" });
    api.post(ADMIN, CONNECT, body.clone()).await.error(400, "invalid_credential");

    let api = Api::new();
    api.test.github.script().account.permissions = vec!["metadata".to_owned()];
    let message = api.post(ADMIN, CONNECT, body).await.error(400, "missing_permissions");
    assert!(message.contains("contents, issues, pull_requests"), "{message}");
}

#[tokio::test]
async fn a_short_token_is_refused_without_repeating_it() {
    let reply = Api::new().post(ADMIN, CONNECT, json!({ "token": "s3cret" })).await;
    let message = reply.error(422, "validation_error");
    assert!(message.contains("token: must have at least 8 characters"), "{message}");
    assert!(!message.contains("s3cret"), "{message}");
}

#[tokio::test]
async fn connections_are_tested_and_deleted_in_the_background() {
    let api = Api::new();
    let id = connect(&api).await["id"].as_str().unwrap().to_owned();
    let path = format!("{CONNECTIONS}/{id}");
    let working = api.post(ADMIN, &format!("{path}/test"), json!(null)).await.ok(200);
    assert_eq!(working["ok"], true);
    assert_eq!(working["rate_limit"]["limit"], 5000);
    api.test.github.script().unauthorized = true;
    let broken = api.post(ADMIN, &format!("{path}/test"), json!(null)).await.ok(200);
    let nothing = Value::Null;
    let expected =
        json!({ "ok": false, "status": "broken", "permissions": nothing, "rate_limit": nothing });
    assert_eq!(broken, expected);

    let deleted = api.delete(ADMIN, &path).await.ok(202);
    assert_eq!(deleted, json!({ "repository_count": 0 }));
    assert_eq!(api.last_audit(), audit("github.disconnect", &id));
    let listed = api.get(ADMIN, CONNECTIONS).await.ok(200);
    assert_eq!(listed[0]["status"], "deleting");
    assert_eq!(api.test.store.tables().jobs.len(), 1);

    let unknown = format!("{CONNECTIONS}/{}", Uuid::new_v4());
    api.delete(ADMIN, &unknown).await.error(404, "not_found");
    api.post(ADMIN, &format!("{unknown}/test"), json!(null)).await.error(404, "not_found");
}

#[tokio::test]
async fn repositories_are_discovered_through_a_connection() {
    let api = Api::new();
    api.test.github.script().repositories = vec![repository_data(1, "cyberdyne/a")];
    let id = connect(&api).await["id"].as_str().unwrap().to_owned();
    for (path, operation) in [
        (format!("/api/v1/repos/discover/{id}"), "repos.discover"),
        (format!("/api/v1/github/app/installations/{id}/repos"), "github.app_discover"),
    ] {
        let found = api.post(ADMIN, &path, json!(null)).await.ok(200);
        assert_eq!(found[0]["full_name"], "cyberdyne/a");
        assert_eq!(found[0]["enabled"], false);
        assert_eq!(api.last_audit(), audit(operation, &id));
    }
}

// -- GitHub App ------------------------------------------------------------------------------

fn location(reply: &Reply) -> &str {
    assert_eq!(reply.status, 303, "{}", reply.text);
    reply.headers["location"].to_str().unwrap()
}

#[tokio::test]
async fn an_app_is_created_installed_and_connected() {
    let api = Api::with(&[("PUBLIC_WEB_BASE_URL", "https://web.example.ai/")]);
    let start = "/api/v1/github/app/manifest?organization=cyberdyne";
    let start = api.get(ADMIN, start).await.ok(200);
    assert_eq!(start["manifest"]["default_permissions"]["contents"], "read");
    let post_url = start["post_url"].as_str().unwrap();
    assert!(post_url.starts_with("https://github.com/organizations/cyberdyne/"), "{post_url}");

    let state = start["state"].as_str().unwrap();
    let callback = format!("/api/v1/github/app/manifest-callback?code=abc&state={state}");
    let created = api.get(NO_TOKEN, &callback).await;
    assert!(location(&created).ends_with("/installations/new"));
    let setup = format!("/api/v1/github/app/setup?installation_id=9&state={state}");
    let installed = api.get(NO_TOKEN, &format!("{setup}&setup_action=install")).await;
    assert_eq!(location(&installed), "https://web.example.ai/connections?app_connected=1");
    let connections = api.get(ADMIN, CONNECTIONS).await.ok(200);
    assert_eq!(connections[0]["installation_id"], "9");
    assert_eq!(connections[0]["status"], "active");
}

#[tokio::test]
async fn a_callback_with_a_forged_state_returns_to_the_web_app_with_an_error() {
    let api = Api::new();
    let web = "https://mnemosyne.coolify.cyberdynecorp.ai/connections?app_error=";
    for path in [
        "/api/v1/github/app/manifest-callback?code=abc&state=forged.state",
        "/api/v1/github/app/setup?installation_id=9&state=forged.state",
    ] {
        let reply = api.get(NO_TOKEN, path).await;
        let error = location(&reply).strip_prefix(web).unwrap();
        assert!(!error.is_empty() && !error.contains([' ', '&', '/', '\'']), "{error}");
    }
    assert!(api.test.store.tables().connections.is_empty());
    let incomplete = "/api/v1/github/app/manifest-callback?code=abc";
    api.get(NO_TOKEN, incomplete).await.error(422, "validation_error");
}

// -- organizations and history -----------------------------------------------------------------

#[tokio::test]
async fn organizations_are_listed_with_counts_and_switched() {
    let api = Api::new();
    api.add(repository("cyberdyne/a"));
    let mut disabled = repository("cyberdyne/b");
    disabled.enabled = false;
    api.add(disabled);
    api.test.store.tables().organizations.insert("cyberdyne".to_owned(), true);
    let expected = |sync_enabled: bool| {
        json!({ "login": "cyberdyne", "sync_enabled": sync_enabled,
                "total_repos": 2, "enabled_repos": 1 })
    };
    let path = "/api/v1/github/organizations";
    assert_eq!(api.get(ADMIN, path).await.ok(200), json!([expected(true)]));

    let patch = async |login: &str, body| {
        api.call(Method::PATCH, &format!("{path}/{login}"), ADMIN, Some(body)).await
    };
    let off = json!({ "sync_enabled": false });
    assert_eq!(patch("cyberdyne", off.clone()).await.ok(200), expected(false));
    assert_eq!(api.last_audit(), audit("github.org_sync", "cyberdyne:sync_enabled=false"));
    patch("unknown", off).await.error(404, "not_found");
}

#[tokio::test]
async fn sync_history_shows_why_jobs_failed() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let mut job = SyncJob::new(repo.id, IndexingMode::DocsOnly, Some("schedule".to_owned()));
    job.plan();
    job.record_step(SyncStep::Metadata, Ok(1));
    job.record_step(SyncStep::Docs, Err("rate limited".to_owned()));
    let orphan = SyncJob::new(Uuid::new_v4(), IndexingMode::DocsOnly, None);
    let run = SyncRun {
        id: Uuid::new_v4(),
        trigger: "schedule".to_owned(),
        started_at: DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
        finished_at: DateTime::from_timestamp(1_800_000_000, 12_000_000).unwrap(),
        discovered: 1,
        newly_enabled: 0,
        skipped_archived: 0,
        enqueued: 1,
        skipped: 0,
        failed: 0,
    };
    {
        let mut tables = api.test.store.tables();
        tables.sync_jobs.extend([job, orphan]);
        tables.sync_runs.push(run);
    }
    let jobs = api.get(ADMIN, "/api/v1/admin/sync-jobs").await.ok(200);
    let jobs = jobs.as_array().unwrap();
    let of_repo = jobs.iter().find(|job| job["repository_id"] == json!(repo.id)).unwrap();
    assert_eq!(of_repo["repository_full_name"], "cyberdyne/a");
    assert_eq!(of_repo["errors"], json!(["rate limited"]));
    let orphan = jobs.iter().find(|job| job["repository_id"] != json!(repo.id)).unwrap();
    assert_eq!(orphan["repository_full_name"], Value::Null);

    let runs = api.get(ADMIN, "/api/v1/admin/sync-runs").await.ok(200);
    assert_eq!(runs[0]["started_at"], "2027-01-15T08:00:00Z");
    assert_eq!(runs[0]["finished_at"], "2027-01-15T08:00:00.012000Z");
}

// -- API keys ------------------------------------------------------------------------------------

#[tokio::test]
async fn an_api_key_is_shown_once() {
    let api = Api::new();
    let body = json!({ "label": "ci", "expires_in_days": 30, "allowed_organizations": ["Acme"] });
    let created = api.post(ADMIN, API_KEYS, body).await.ok(201);
    let secret = created["key"].as_str().unwrap();
    assert!(secret.starts_with("mnem_") && secret.starts_with(created["prefix"].as_str().unwrap()));
    assert_eq!(created["created_by"], "admin-1");
    assert_eq!(created["allowed_organizations"], json!(["acme"]));
    assert!(created["expires_at"].is_string());
    assert_eq!(api.last_audit(), audit("apikey.create", created["id"].as_str().unwrap()));

    let listed = api.get(ADMIN, API_KEYS).await;
    assert!(!listed.text.contains(secret) && !listed.text.contains("hash"));
    assert_eq!(listed.ok(200)[0]["label"], "ci");
}

#[tokio::test]
async fn an_api_key_without_options_never_expires_and_sees_everything() {
    let created = Api::new().post(ADMIN, API_KEYS, json!({ "label": "ci" })).await.ok(201);
    assert_eq!(created["expires_at"], Value::Null);
    assert_eq!(created["allowed_organizations"], Value::Null);
}

#[tokio::test]
async fn invalid_api_keys_are_not_created() {
    let api = Api::new();
    for body in [
        json!({}),
        json!({ "label": "" }),
        json!({ "label": "é".repeat(201) }),
        json!({ "label": "ci", "expires_in_days": 0 }),
        json!({ "label": "ci", "expires_in_days": 3651 }),
        // An empty list must not become a key for every organization.
        json!({ "label": "ci", "allowed_organizations": [] }),
    ] {
        api.post(ADMIN, API_KEYS, body).await.error(422, "validation_error");
    }
    assert!(api.test.store.tables().api_keys.is_empty());
    api.post(ADMIN, API_KEYS, json!({ "label": "é".repeat(200) })).await.ok(201);
}

#[tokio::test]
async fn api_keys_are_revoked_and_deleted() {
    let api = Api::new();
    let created = api.post(ADMIN, API_KEYS, json!({ "label": "ci" })).await.ok(201);
    let id = created["id"].as_str().unwrap();
    let path = format!("{API_KEYS}/{id}");
    api.post(ADMIN, &format!("{path}/revoke"), json!(null)).await.ok(204);
    assert_eq!(api.last_audit(), audit("apikey.revoke", id));
    assert_eq!(api.get(ADMIN, API_KEYS).await.ok(200)[0]["revoked"], true);
    api.delete(ADMIN, &path).await.ok(204);
    assert_eq!(api.last_audit(), audit("apikey.delete", id));
    assert_eq!(api.get(ADMIN, API_KEYS).await.ok(200), json!([]));
    api.delete(ADMIN, &path).await.error(404, "not_found");
    api.post(ADMIN, &format!("{path}/revoke"), json!(null)).await.error(404, "not_found");
}

// -- the API as a whole -------------------------------------------------------------------------

#[tokio::test]
async fn browsers_may_call_only_from_configured_origins() {
    let api = Api::with(&[("CORS_ALLOWED_ORIGINS", "https://web.example.ai, https://b.example")]);
    let preflight = async |origin: &str| {
        let request = Request::options("/api/v1/repos")
            .header("origin", origin)
            .header("access-control-request-method", "PATCH")
            .header("access-control-request-headers", "authorization");
        api.send(request.body(Body::empty()).unwrap()).await.headers
    };
    let headers = preflight("https://web.example.ai").await;
    assert_eq!(headers["access-control-allow-origin"], "https://web.example.ai");
    assert_eq!(headers["access-control-allow-methods"], "GET,POST,PATCH,DELETE,OPTIONS");
    assert_eq!(headers["access-control-allow-headers"], "authorization,content-type");
    assert_eq!(headers["access-control-max-age"], "3600");
    assert!(!preflight("https://evil.example").await.contains_key("access-control-allow-origin"));

    // Browsers can read refusals, too.
    let request = Request::get("/api/v1/repos").header("origin", "https://b.example");
    let refused = api.send(request.body(Body::empty()).unwrap()).await;
    assert_eq!(refused.status, 401);
    assert_eq!(refused.headers["access-control-allow-origin"], "https://b.example");
}

#[tokio::test]
async fn unknown_paths_and_ids_use_the_error_format() {
    let api = Api::new();
    api.get(USER, "/api/v1/nothing").await.error(404, "not_found");
    let message = api.get(USER, "/api/v1/repos/7/summary").await.error(422, "validation_error");
    assert!(message.contains("repo_id"), "{message}");
    let invalid = Request::post("/api/v1/intelligence/compare")
        .header("authorization", "Bearer user")
        .body(Body::from("{"))
        .unwrap();
    api.send(invalid).await.error(422, "validation_error");
}

#[tokio::test]
async fn internal_failures_do_not_reveal_their_cause() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    api.test.store.tables().broken_queue_for.insert(repo.id);
    let path = format!("/api/v1/repos/{}/sync", repo.id);
    let message = api.post(ADMIN, &path, json!(null)).await.error(500, "internal_error");
    assert_eq!(message, "an internal error occurred");
}
