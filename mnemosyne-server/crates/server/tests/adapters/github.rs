use std::sync::Arc;
use std::time::Duration;

use mnemosyne_core::domain::entities::Issue;
use mnemosyne_core::domain::enums::{IssueState, PullRequestState, RepositoryVisibility};
use mnemosyne_core::ports::{
    GitHub, GitHubError, GitHubResult, IssueOrPullRequest, RepositoryAccess,
};
use mnemosyne_server::github::GitHubClient;
use mnemosyne_server::object_storage::{ObjectStorage, StorageSettings};
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::matchers::{any, method, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::{calls, http, json as answer, on, once};

const REPOSITORY: &str = "/repos/cyberdyne/a";

/// GitHub and the object storage its payloads are stored in.
struct Servers {
    github: MockServer,
    storage: MockServer,
}

impl Servers {
    async fn start() -> Self {
        let servers =
            Self { github: MockServer::start().await, storage: MockServer::start().await };
        Mock::given(any()).respond_with(ResponseTemplate::new(200)).mount(&servers.storage).await;
        servers
    }

    async fn with(route: &str, body: Value) -> Self {
        let servers = Self::start().await;
        on(&servers.github, "GET", route, answer(body)).await;
        servers
    }

    fn client(&self) -> GitHubClient {
        let endpoint = self.storage.address().to_string();
        let storage = StorageSettings {
            endpoint: &endpoint,
            secure: false,
            bucket: "snapshots",
            access_key: "key",
            secret_key: "secret",
        };
        let storage = Arc::new(ObjectStorage::new(http(), &storage).unwrap());
        GitHubClient::new(http(), &self.github.uri(), Duration::from_secs(60), storage)
    }

    /// The stored snapshots as (key, content).
    async fn snapshots(&self) -> Vec<(String, Value)> {
        let requests = self.storage.received_requests().await.unwrap();
        let writes = requests.iter().filter(|request| request.method.as_str() == "PUT");
        writes
            .map(|request| {
                let key = request.url.path().strip_prefix("/snapshots/").unwrap().to_owned();
                (key, serde_json::from_slice(&request.body).unwrap())
            })
            .collect()
    }
}

fn access(full_name: &str) -> RepositoryAccess<'_> {
    RepositoryAccess { token: "ghp_test", full_name, repository_id: Uuid::nil() }
}

fn repository(id: i64, full_name: &str) -> Value {
    json!({"id": id, "full_name": full_name, "visibility": "private", "default_branch": "main"})
}

fn issue(number: i64) -> Value {
    json!({
        "id": 10 + number, "number": number, "title": "bug", "state": "open",
        "user": {"login": "alice"}, "labels": [{"name": "bug"}, "plain"],
        "assignees": [{"login": "bob"}], "milestone": {"title": "v1"}, "comments": 2,
        "created_at": "2026-06-01T00:00:00Z",
    })
}

/// The next page of a listing is at `url`.
fn followed_by(url: &str, page: Value) -> ResponseTemplate {
    answer(page).insert_header("link", format!("<{url}>; rel=\"next\"").as_str())
}

// -- pagination -----------------------------------------------------------------------

#[tokio::test]
async fn listings_are_read_page_by_page() {
    let servers = Servers::start().await;
    let next = format!("{}/user/repos?page=2", servers.github.uri());
    let last = json!([{"id": 2, "full_name": "cyberdyne/b", "private": false, "archived": true}]);
    Mock::given(query_param("page", "2")).respond_with(answer(last)).mount(&servers.github).await;
    Mock::given(query_param("per_page", "100"))
        .and(query_param("affiliation", "owner,organization_member"))
        .respond_with(followed_by(&next, json!([repository(1, "cyberdyne/a")])))
        .mount(&servers.github)
        .await;

    let repositories = servers.client().list_repositories("ghp_test").await.unwrap();
    assert_eq!(repositories.len(), 2);
    assert_eq!(repositories[0].visibility, RepositoryVisibility::Private);
    assert_eq!(repositories[1].full_name, "cyberdyne/b");
    assert_eq!(repositories[1].visibility, RepositoryVisibility::Public);
    assert_eq!(repositories[1].default_branch, "main");
    assert!(repositories[1].archived);
}

#[tokio::test]
async fn a_link_to_another_host_does_not_receive_the_token() {
    let servers = Servers::start().await;
    let elsewhere = MockServer::start().await;
    let link = format!("{}/evil?page=2", elsewhere.uri());
    let page = followed_by(&link, json!([issue(1)]));
    on(&servers.github, "GET", "/repos/cyberdyne/a/issues", page).await;

    let issues = servers.client().issues(access("cyberdyne/a")).await.unwrap();
    assert_eq!(issues.len(), 1);
    assert!(elsewhere.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_redirect_does_not_receive_the_token() {
    let servers = Servers::start().await;
    let elsewhere = MockServer::start().await;
    let redirect = ResponseTemplate::new(302).insert_header("location", elsewhere.uri().as_str());
    on(&servers.github, "GET", REPOSITORY, redirect).await;
    assert!(servers.client().repository(access("cyberdyne/a")).await.is_err());
    assert!(elsewhere.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn installation_repositories_are_unwrapped() {
    let body = json!({"total_count": 1, "repositories": [repository(1, "cyberdyne/a")]});
    let servers = Servers::with("/installation/repositories", body).await;
    let repositories = servers.client().list_installation_repositories("ghs_x").await.unwrap();
    assert_eq!(repositories[0].full_name, "cyberdyne/a");
}

// -- repository data ------------------------------------------------------------------

#[tokio::test]
async fn issues_leave_out_pull_requests_but_the_snapshot_keeps_everything() {
    let servers = Servers::start().await;
    let route = "/repos/cyberdyne/a/issues";
    let next = format!("{}{route}?page=2", servers.github.uri());
    let mut disguised = issue(2);
    disguised["pull_request"] = json!({"url": "..."});
    once(&servers.github, "GET", route, followed_by(&next, json!([issue(1), disguised]))).await;
    let mut without_user = issue(3);
    without_user["user"] = Value::Null;
    on(&servers.github, "GET", route, answer(json!([without_user]))).await;

    let issues = servers.client().issues(access("cyberdyne/a")).await.unwrap();
    assert_eq!(issues.iter().map(|issue| issue.number).collect::<Vec<_>>(), [1, 3]);
    let Issue { author, labels, assignees, milestone, comments_count, state, .. } = &issues[0];
    assert_eq!(author.as_deref(), Some("alice"));
    assert_eq!(labels, &["bug", "plain"]);
    assert_eq!(assignees, &["bob"]);
    assert_eq!(milestone.as_deref(), Some("v1"));
    assert_eq!((*comments_count, *state), (2, IssueState::Open));
    assert_eq!(issues[1].author, None);

    let snapshots = servers.snapshots().await;
    assert_eq!(snapshots[0].0, "raw/github/repos/cyberdyne/a/issues.json");
    assert_eq!(snapshots[0].1.as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn payloads_are_stored_even_when_they_cannot_be_decoded() {
    let servers = Servers::with(REPOSITORY, json!({"unexpected": true})).await;
    assert!(servers.client().repository(access("cyberdyne/a")).await.is_err());
    let key = "raw/github/repos/cyberdyne/a/metadata.json".to_owned();
    assert_eq!(servers.snapshots().await, [(key, json!({"unexpected": true}))]);
}

#[tokio::test]
async fn a_failed_snapshot_fails_the_request() {
    let servers = Servers::with(REPOSITORY, repository(1, "cyberdyne/a")).await;
    servers.storage.reset().await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&servers.storage)
        .await;
    assert!(servers.client().repository(access("cyberdyne/a")).await.is_err());
}

#[tokio::test]
async fn single_issues_tell_pull_requests_apart() {
    let servers = Servers::with("/repos/cyberdyne/a/issues/42", issue(42)).await;
    let mut disguised = issue(43);
    disguised["pull_request"] = json!({});
    on(&servers.github, "GET", "/repos/cyberdyne/a/issues/43", answer(disguised)).await;
    let client = servers.client();
    let found = client.issue(access("cyberdyne/a"), 42).await.unwrap();
    assert!(matches!(found, IssueOrPullRequest::Issue(issue) if issue.number == 42));
    let found = client.issue(access("cyberdyne/a"), 43).await.unwrap();
    assert_eq!(found, IssueOrPullRequest::PullRequest);
}

#[tokio::test]
async fn pull_requests_include_their_reviews() {
    let pull = json!({
        "id": 21, "number": 5, "title": "feat", "state": "closed", "user": {"login": "bob"},
        "created_at": "2026-06-01T00:00:00Z", "merged_at": "2026-06-03T00:00:00Z",
        "additions": 10, "deletions": 2,
    });
    let review = |login: &str, state: &str, at: &str| json!({"user": {"login": login}, "state": state, "submitted_at": at});
    let reviews = json!([
        review("dave", "COMMENTED", "2026-06-02T12:00:00Z"),
        review("carol", "COMMENTED", "2026-06-02T00:00:00Z"),
        {"user": null, "state": "PENDING", "submitted_at": null},
        review("carol", "APPROVED", "2026-06-02T13:00:00Z"),
    ]);
    let servers = Servers::with("/repos/cyberdyne/a/pulls", json!([pull.clone()])).await;
    on(&servers.github, "GET", "/repos/cyberdyne/a/pulls/5", answer(pull)).await;
    on(&servers.github, "GET", "/repos/cyberdyne/a/pulls/5/reviews", answer(reviews)).await;

    let client = servers.client();
    let listed = client.pull_requests(access("cyberdyne/a")).await.unwrap().remove(0);
    let single = client.pull_request(access("cyberdyne/a"), 5).await.unwrap();
    for pull in [listed, single] {
        assert_eq!((pull.merged, pull.state), (true, PullRequestState::Merged));
        assert_eq!(pull.reviewers, ["carol", "dave"]);
        assert_eq!(pull.first_review_at.unwrap().to_rfc3339(), "2026-06-02T00:00:00+00:00");
        assert_eq!(pull.review_decision.as_deref(), Some("APPROVED"));
        assert_eq!((pull.additions, pull.deletions, pull.changed_files), (10, 2, 0));
    }
    assert_eq!(servers.snapshots().await[0].0, "raw/github/repos/cyberdyne/a/prs.json");
}

#[tokio::test]
async fn milestones_may_have_no_due_date() {
    let body = json!([
        {"number": 1, "title": "v1", "state": "open", "due_on": "2026-08-01T00:00:00Z",
         "open_issues": 3, "closed_issues": 7},
        {"number": 2, "title": "backlog", "state": "open", "due_on": null},
    ]);
    let servers = Servers::with("/repos/cyberdyne/a/milestones", body).await;
    let milestones = servers.client().milestones(access("cyberdyne/a")).await.unwrap();
    assert!(milestones[0].due_on.is_some() && milestones[1].due_on.is_none());
    assert_eq!((milestones[0].open_issues, milestones[0].closed_issues), (3, 7));
}

#[tokio::test]
async fn trees_list_files_and_mark_binaries() {
    let body = json!({"tree": [
        {"type": "blob", "path": "src/app.py", "sha": "s1", "size": 10},
        {"type": "blob", "path": "art/logo.PNG", "sha": "s2", "size": 999},
        {"type": "blob", "path": "dir.png/README", "sha": "s3"},
        {"type": "tree", "path": "src"},
        {"type": "commit", "path": "submodule"},
    ]});
    let servers = Servers::with("/repos/cyberdyne/a/git/trees/feature/x", body).await;
    let files = servers.client().tree(access("cyberdyne/a"), "feature/x").await.unwrap();
    let files: Vec<_> = files.iter().map(|file| (file.path.as_str(), file.is_binary)).collect();
    assert_eq!(files, [("src/app.py", false), ("art/logo.PNG", true), ("dir.png/README", false)]);
}

#[tokio::test]
async fn file_content_is_decoded() {
    let servers = Servers::start().await;
    let text =
        |encoding: &str, content: &str| answer(json!({"encoding": encoding, "content": content}));
    let file = |name: &str| format!("/repos/cyberdyne/a/contents/{name}");
    on(&servers.github, "GET", &file("README.md"), text("base64", "IyBI\nZWxs\nbw==\n")).await;
    on(&servers.github, "GET", &file("latin1.txt"), text("base64", "Y2Fm6Q==")).await;
    on(&servers.github, "GET", &file("dir/a%20b%3F.py"), text("none", "")).await;

    let client = servers.client();
    let read = async |path| client.file_content(access("cyberdyne/a"), path).await.unwrap();
    assert_eq!(read("README.md").await, "# Hello");
    assert_eq!(read("latin1.txt").await, "caf\u{fffd}");
    assert_eq!(read("dir/a b?.py").await, "");
}

#[tokio::test]
async fn releases_and_alerts_are_summarized() {
    let servers = Servers::with("/repos/cyberdyne/a/releases", json!([{"id": 1}])).await;
    on(&servers.github, "GET", "/repos/cyberdyne/b/releases", answer(json!([]))).await;
    let alert = |severity: &str| json!({"security_advisory": {"severity": severity}});
    let alerts = json!([alert("critical"), alert("high"), alert("high"), alert("low"), {}]);
    on(&servers.github, "GET", "/repos/cyberdyne/a/dependabot/alerts", answer(alerts)).await;
    let forbidden = ResponseTemplate::new(403).set_body_string("Dependabot alerts are disabled");
    on(&servers.github, "GET", "/repos/cyberdyne/b/dependabot/alerts", forbidden).await;

    let client = servers.client();
    let (a, b, missing) = (access("cyberdyne/a"), access("cyberdyne/b"), access("cyberdyne/c"));
    assert!(client.has_releases(a).await.unwrap());
    assert!(!client.has_releases(b).await.unwrap());
    assert_eq!(client.vulnerabilities(a).await.unwrap(), Some(json!({"critical": 1, "high": 2})));
    assert_eq!(client.vulnerabilities(b).await.unwrap(), None);
    assert_eq!(client.vulnerabilities(missing).await.unwrap(), None);
}

// -- credentials ------------------------------------------------------------------------

#[tokio::test]
async fn permissions_of_a_token_are_probed() {
    let servers = Servers::with("/user", json!({"login": "leo", "type": "User"})).await;
    let info = servers.client().validate_token("ghp_test").await.unwrap();
    assert_eq!((info.login.as_str(), info.owner_type.as_str()), ("leo", "User"));
    assert_eq!(info.permissions, ["metadata"]);

    on(&servers.github, "GET", "/user/repos", answer(json!([]))).await;
    on(&servers.github, "GET", "/issues", answer(json!([]))).await;
    let info = servers.client().validate_token("ghp_test").await.unwrap();
    assert_eq!(info.permissions, ["contents", "issues", "metadata", "pull_requests"]);
}

#[tokio::test]
async fn an_installation_belongs_to_the_owner_of_its_repositories() {
    let mut first = repository(1, "cyberdyne/a");
    first["owner"] = json!({"login": "cyberdyne"});
    let servers =
        Servers::with("/installation/repositories", json!({"repositories": [first]})).await;
    let client = servers.client();
    let info = client.validate_installation_token("ghs_x", None).await.unwrap();
    assert_eq!((info.login.as_str(), info.permissions.len()), ("cyberdyne", 4));
    let info = client.validate_installation_token("ghs_x", Some("other")).await.unwrap();
    assert_eq!(info.login, "other");
}

// -- failures ---------------------------------------------------------------------------

async fn repository_after(answers: Vec<ResponseTemplate>) -> (GitHubResult<i64>, usize) {
    let servers = Servers::start().await;
    for answer in answers {
        once(&servers.github, "GET", REPOSITORY, answer).await;
    }
    on(&servers.github, "GET", REPOSITORY, answer(repository(1, "cyberdyne/a"))).await;
    let result = servers.client().repository(access("cyberdyne/a")).await;
    (result.map(|repository| repository.github_id), calls(&servers.github, REPOSITORY).await)
}

#[tokio::test]
async fn refusals_are_told_apart() {
    let (result, _) = repository_after(vec![ResponseTemplate::new(401)]).await;
    assert!(matches!(result, Err(GitHubError::Unauthorized(_))));
    let (result, _) = repository_after(vec![ResponseTemplate::new(404)]).await;
    assert!(matches!(result, Err(GitHubError::NotFound(_))));
    let (result, requests) = repository_after(vec![ResponseTemplate::new(403)]).await;
    assert!(matches!(result, Err(GitHubError::Other(_))));
    assert_eq!(requests, 1);
}

#[tokio::test]
async fn a_short_rate_limit_is_waited_for() {
    let primary = ResponseTemplate::new(403)
        .insert_header("x-ratelimit-remaining", "0")
        .insert_header("x-ratelimit-reset", "0");
    let secondary = ResponseTemplate::new(429).insert_header("retry-after", "1");
    let unannounced = ResponseTemplate::new(403).set_body_string("secondary Rate Limit");
    for limited in [primary, secondary, unannounced] {
        let (result, requests) = repository_after(vec![limited]).await;
        assert_eq!((result.unwrap(), requests), (1, 2));
    }
}

#[tokio::test]
async fn a_long_rate_limit_fails_at_once() {
    let limited = ResponseTemplate::new(403)
        .insert_header("x-ratelimit-remaining", "0")
        .insert_header("x-ratelimit-reset", "9999999999");
    let (result, requests) = repository_after(vec![limited]).await;
    assert!(matches!(result, Err(GitHubError::RateLimited(_))));
    assert_eq!(requests, 1);
}

#[tokio::test]
async fn a_rate_limit_is_waited_for_three_times() {
    let limited = || ResponseTemplate::new(429).insert_header("retry-after", "1");
    let (result, requests) = repository_after((0..5).map(|_| limited()).collect()).await;
    assert!(matches!(result, Err(GitHubError::RateLimited(_))));
    assert_eq!(requests, 4);
}

#[tokio::test]
async fn server_errors_are_retried_twice() {
    let failure = || ResponseTemplate::new(502);
    let (result, requests) = repository_after(vec![failure()]).await;
    assert_eq!((result.unwrap(), requests), (1, 2));
    let (result, requests) = repository_after(vec![failure(), failure(), failure()]).await;
    assert!(matches!(result, Err(GitHubError::Other(_))));
    assert_eq!(requests, 3);
}

#[tokio::test]
async fn the_rate_limit_can_be_read() {
    let body = json!({"resources": {"core": {"limit": 5000, "remaining": 42, "used": 1}}});
    let servers = Servers::with("/rate_limit", body).await;
    let limit = servers.client().rate_limit("ghp_test").await.unwrap();
    assert_eq!(limit, json!({"limit": 5000, "remaining": 42}));
}
