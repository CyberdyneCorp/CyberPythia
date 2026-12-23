use axum::body::Body;
use axum::http::{Method, Request};
use mnemosyne_core::testing::repository;
use serde_json::json;
use uuid::Uuid;

use super::{ADMIN, Api, NO_TOKEN, USER};

const ID: &str = "00000000-0000-4000-8000-000000000000";

/// Method, path and documented security of every operation.
async fn operations(api: &Api) -> Vec<(Method, String, bool)> {
    let document = api.get(NO_TOKEN, "/openapi.json").await.ok(200);
    let mut operations = Vec::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        let path = path.replace("{login}", "acme").replace("{organization}", "acme");
        let path: Vec<_> =
            path.split('/').map(|part| if part.starts_with('{') { ID } else { part }).collect();
        for (method, operation) in item.as_object().unwrap() {
            let method = method.to_uppercase().parse().unwrap();
            operations.push((method, path.join("/"), operation["security"].is_array()));
        }
    }
    operations
}

fn is_administrative(method: &Method, path: &str) -> bool {
    let selection = ["/repos/selection", "/repos/sync-all", "/sync", "/repos/discover/"];
    ["/api/v1/admin/", "/api/v1/github/", "/api/v1/api-keys"].iter().any(|p| path.starts_with(p))
        || method == Method::PATCH
        || path.contains(selection[3])
        || selection[..3].iter().any(|end| path.ends_with(end))
}

#[tokio::test]
async fn every_protected_operation_refuses_anonymous_and_unentitled_callers() {
    let api = Api::new();
    let protected: Vec<_> = operations(&api).await.into_iter().filter(|(.., s)| *s).collect();
    assert_eq!(protected.len(), 76);
    for (method, path, _) in protected {
        let reply = api.call(method.clone(), &path, NO_TOKEN, None).await;
        assert_eq!(reply.headers["www-authenticate"], "Bearer", "{method} {path}");
        reply.error(401, "unauthenticated");
        let reply = api.call(method.clone(), &path, "unentitled", None).await;
        reply.error(403, "missing_entitlement");
        if is_administrative(&method, &path) {
            api.call(method, &path, USER, None).await.error(403, "admin_required");
        }
    }
}

#[tokio::test]
async fn only_these_operations_are_public() {
    let api = Api::new();
    let public = operations(&api).await.into_iter().filter(|(.., secured)| !secured);
    let public: Vec<_> = public.map(|(_, path, _)| path).collect();
    let expected = [
        "/api/v1/github/app/manifest-callback",
        "/api/v1/github/app/setup",
        "/api/v1/health",
        "/api/v1/webhooks/github",
    ];
    assert_eq!(public, expected);
}

#[tokio::test]
async fn invalid_tokens_are_refused_without_a_reason_and_recorded() {
    let api = Api::new();
    let message = api.get("bogus", "/api/v1/repos").await.error(401, "unauthenticated");
    assert_eq!(message, "invalid token");
    let denied = ("auth.GET /api/v1/repos".to_owned(), None, "denied".to_owned());
    assert_eq!(api.last_audit(), denied);
}

#[tokio::test]
async fn a_long_path_does_not_keep_a_denied_request_from_being_recorded() {
    let api = Api::new();
    let path = format!("/api/v1/intelligence/organizations/{}/digest", "é".repeat(300));
    let path = percent_encoding::utf8_percent_encode(&path, percent_encoding::CONTROLS).to_string();
    api.get("unentitled", &path).await.error(403, "missing_entitlement");
    assert_eq!(api.last_audit().0.chars().count(), 200);
}

#[tokio::test]
async fn users_agents_and_administrators_may_read() {
    let api = Api::new();
    for token in [USER, "agent", "read-only", ADMIN, "scope-admin"] {
        api.get(token, "/api/v1/repos").await.ok(200);
    }
}

#[tokio::test]
async fn administrators_are_recognized_by_flag_or_scope() {
    let api = Api::new();
    for token in [ADMIN, "scope-admin"] {
        api.get(token, "/api/v1/api-keys").await.ok(200);
    }
}

#[tokio::test]
async fn a_revoked_administrator_is_refused_although_the_token_looks_valid() {
    let api = Api::new();
    api.get("revoked-admin", "/api/v1/repos").await.ok(200);
    api.get("revoked-admin", "/api/v1/api-keys").await.error(401, "unauthenticated");

    let trusting = Api::with(&[("AUTH_FORCE_INTROSPECT_ADMIN", "false")]);
    trusting.get("revoked-admin", "/api/v1/api-keys").await.ok(200);
}

#[tokio::test]
async fn an_unreachable_identity_provider_is_not_an_invalid_token() {
    let api = Api::new();
    let message = api.get("auth-down", "/api/v1/repos").await.error(503, "upstream_unavailable");
    assert!(!message.contains("10.0.0.1"), "{message}");
}

#[tokio::test]
async fn the_authorization_scheme_ignores_case_but_must_be_bearer() {
    let api = Api::new();
    for (header, status) in [
        ("bearer user", 200),
        ("BEARER user", 200),
        ("Basic user", 401),
        ("user", 401),
        ("Bearer ", 401),
    ] {
        let request = Request::get("/api/v1/repos").header("authorization", header);
        assert_eq!(api.send(request.body(Body::empty()).unwrap()).await.status, status, "{header}");
    }
}

#[tokio::test]
async fn read_only_callers_cannot_change_memories() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let memories = format!("/api/v1/repos/{}/memories", repo.id);
    let note = json!({ "content": "note" });
    let org = "/api/v1/intelligence/organizations/cyberdyne/memories";
    api.post("read-only", &memories, note.clone()).await.error(403, "read_only");
    api.post("read-only", org, note.clone()).await.error(403, "read_only");
    api.delete("read-only", &format!("{memories}/{ID}")).await.error(403, "read_only");
    assert_eq!(api.last_audit().2, "denied");
    assert!(api.test.store.tables().memories.is_empty());
    api.get("read-only", &memories).await.ok(200);
    api.post(USER, &memories, note).await.ok(201);
}

#[tokio::test]
async fn callers_see_only_their_organizations() {
    let api = Api::new();
    let own = api.add(repository("cyberdyne/a"));
    let other = api.add(repository("acme/b"));
    let names = |page: serde_json::Value| -> Vec<String> {
        let items = page["items"].as_array().unwrap().clone();
        items.iter().map(|item| item["full_name"].as_str().unwrap().to_owned()).collect()
    };
    let scoped = api.get("cyberdyne-only", "/api/v1/repos").await.ok(200);
    assert_eq!(names(scoped), ["cyberdyne/a"]);
    let everything = api.get(USER, "/api/v1/repos").await.ok(200);
    assert_eq!(names(everything), ["acme/b", "cyberdyne/a"]);

    let own = format!("/api/v1/repos/{}/summary", own.id);
    api.get("cyberdyne-only", &own).await.ok(200);
    let org = "/api/v1/intelligence/organizations";
    let note = json!({ "content": "note" });
    api.post("cyberdyne-only", &format!("{org}/cyberdyne/memories"), note.clone()).await.ok(201);
    api.post("cyberdyne-only", &format!("{org}/acme/memories"), note).await.error(404, "not_found");

    // Every read of a repository outside the scope answers like an unknown one.
    for (method, path, _) in operations(&api).await {
        let reads_repository = method == Method::GET
            && (path.starts_with(&format!("/api/v1/repos/{ID}/"))
                || path.starts_with(&format!("/api/v1/intelligence/repositories/{ID}/")));
        if reads_repository {
            let path = path.replacen(ID, &other.id.to_string(), 1);
            api.get("cyberdyne-only", &path).await.error(404, "not_found");
        }
    }
}

#[tokio::test]
async fn api_keys_read_their_organizations_and_never_administer() {
    let api = Api::new();
    let own = api.add(repository("cyberdyne/a"));
    let other = api.add(repository("acme/b"));
    let new = json!({ "label": "ci", "allowed_organizations": ["Cyberdyne"] });
    let key = api.post(ADMIN, "/api/v1/api-keys", new).await.ok(201);
    let secret = key["key"].as_str().unwrap();
    let summary = |id: Uuid| format!("/api/v1/repos/{id}/summary");
    api.get(secret, &summary(own.id)).await.ok(200);
    api.get(secret, &summary(other.id)).await.error(404, "not_found");
    api.get(secret, "/api/v1/api-keys").await.error(403, "admin_required");

    let id = key["id"].as_str().unwrap();
    api.post(ADMIN, &format!("/api/v1/api-keys/{id}/revoke"), json!(null)).await.ok(204);
    api.get(secret, &summary(own.id)).await.error(401, "unauthenticated");
}

#[tokio::test]
async fn records_of_refused_credentials_are_limited_for_all_paths_together() {
    let api = Api::with(&[("RATE_LIMIT_DEFAULT", "3/minute")]);
    for id in 0..20 {
        let path = format!("/api/v1/repos/{}/summary", Uuid::from_u128(id));
        assert_eq!(api.get("bogus", &path).await.status, 401);
    }
    assert_eq!(api.test.store.tables().audit.len(), 3);
}

#[tokio::test]
async fn the_limit_for_language_models_counts_all_repositories_together() {
    let api = Api::with(&[("RATE_LIMIT_LLM", "2/minute")]);
    let mut statuses = vec![];
    for id in 0..3 {
        let path = format!("/api/v1/repos/{}/search", Uuid::from_u128(id));
        statuses.push(api.post(USER, &path, json!({ "query": "sign in" })).await.status.as_u16());
    }
    assert_eq!(statuses, [404, 404, 429]);
}
