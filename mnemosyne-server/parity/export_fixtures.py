"""Record inputs and outputs of the Python domain services as JSON fixtures.

The Rust tests replay these files, so both implementations must agree exactly.
Run from `mnemosyne-backend/`:  uv run python ../mnemosyne-server/parity/export_fixtures.py
"""

import json
import sys
from dataclasses import asdict
from datetime import UTC, datetime, timedelta
from pathlib import Path
from uuid import UUID

sys.path.insert(0, str(Path.cwd()))

from app.application.use_cases.sync_repository import _chunk_markdown
from app.domain.entities.issue import Issue
from app.domain.entities.pull_request import PullRequest
from app.domain.entities.webhook_event import WebhookEvent
from app.domain.services import (
    delivery_stats,
    document_classifier,
    file_importance,
    intelligence_rules,
    openspec_parser,
    relevance,
    secret_scanner,
    signed_state,
    webhook_router,
    webhook_signature,
)
from app.domain.services.api_key_factory import display_prefix, hash_api_key
from app.domain.services.code_chunker import HeuristicCodeChunker
from app.domain.services.issue_metrics import IssueMetricsService
from app.domain.services.path_policy import PathPolicy
from app.domain.services.pr_metrics import PullRequestMetricsService
from app.domain.services.readiness import ReadinessInputs, classify_readiness
from app.domain.services.repository_health import RepositoryHealthService
from app.domain.services.repository_signals import RepositorySignalsService
from app.domain.value_objects.enums import IndexingMode, IssueState, PullRequestState
from app.domain.value_objects.full_name import InvalidFullNameError, RepositoryFullName
from app.domain.value_objects.health import HealthInputs, RepositorySignals
from app.domain.value_objects.identity import CallerIdentity
from app.infrastructure.security.token_encryption import (
    TokenEncryption,
    derive_signed_state_secret,
)
from app.infrastructure.vector.pgvector_store import _hash_embedding

OUT = Path(__file__).parents[1] / "crates/core/tests/fixtures"
NOW = datetime(2026, 7, 10, 12, 0, 0, 123456, tzinfo=UTC)
NIL = UUID(int=0)
KEY = "8Fbp2VYZbYSbi77Yv6y0kJ0hE-pO_TB0aq1V1jXcCAU="


def encode(value: object) -> object:
    if isinstance(value, datetime):
        return value.isoformat()
    if isinstance(value, (set, frozenset)):
        return sorted(value)
    if isinstance(value, UUID):
        return str(value)
    raise TypeError(type(value))


def write(name: str, cases: list[dict]) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    text = json.dumps(cases, indent=1, default=encode, ensure_ascii=False)
    (OUT / f"{name}.json").write_text(text + "\n")
    print(f"{name}: {len(cases)} cases")


# -- chunker -----------------------------------------------------------------

LONG_BODY = "\n".join(f"    x{i} = {i};" for i in range(200))
SOURCES: list[tuple[str | None, str]] = [
    ("Python", ""),
    ("Python", "  \n\t\n"),
    ("Python", "import os\n\nclass A:\n    def m(self):\n        return 1\n\ndef f():\n    pass\n"),
    ("Python", "async def g(x):\n    # note\n    return x\nVALUE = 1\n"),
    ("Python", "def outer():\n\n    def inner():\n        pass\n\n    return inner\n\n\nx = 2"),
    ("Python", "# def no():\nclass Ação:\n    nome = 'é'\n\n\u00a0def odd(): pass\n"),
    ("Python", "def long():\n" + LONG_BODY + "\n"),
    ("Python", "def crlf():\r\n    return 1\r\n\r\nx = 1\r\n"),
    ("Go", "package main\n\nfunc main() {\n\tprintln(1)\n}\n\ntype T struct {\n\tA int\n}\n"),
    ("Go", "func (s *Server) Run() error {\n\treturn nil\n}\n"),
    ("Rust", "pub struct A {\n  x: u8,\n}\nimpl A {\n  pub fn new() -> A { A { x: 1 } }\n}\n"),
    ("Rust", "pub(crate) fn hidden() {}\ntrait T {}\nenum E { A }\n"),
    ("TypeScript", "export async function load() {\n  return 1;\n}\nexport interface P { a: string }\n"),
    ("TypeScript", "const f = (a) => {\n  return a;\n};\nexport class K extends B {\n  m() {}\n}\n"),
    ("C++", "#include <x>\nint main(int argc, char** argv) {\n  if (argc) { return 1; }\n}\n"),
    ("C++", "static void helper(const std::string& s) const\n{\n  return;\n}\nvoid proto(int);\n"),
    ("C++", "class Fwd;\nstruct S;\nint a;\nint b;\nint c;\nint d;\nint e;\nvoid z() {\n}\n"),
    ("C++", "template <typename T>\nstd::vector<T> make(T a, T b) {\n  return {a, b};\n}\n"),
    ("C", "if (x) {\n  y();\n}\nelse if (z) {\n}\nstatic inline int *get(void) {\n  return 0;\n}\n"),
    ("C", "int broken(int a) {\n  while (1) {\n"),
    ("Java", "public final class Main {\n  public static void main(String[] a) {\n  }\n}\n"),
    ("Solidity", "contract C {\n  function f() public {\n  }\n}\nlibrary L {}\n"),
    ("SystemVerilog", "module m;\n  function int f();\n    return 1;\n  endfunction\nendmodule\n"),
    ("Kotlin", "class K {\n fun x() {}\n}\nfun top() {\n}\n"),
    (None, "just\ntext\n"),
    (None, "\n".join(f"line {i}" for i in range(95))),
    ("Markdown", "\n".join(f"line {i}" for i in range(300))),
    ("JavaScript", "function big() {\n" + LONG_BODY + "\n}\n" + "\n" * 90 + "tail();"),
]


def chunker() -> None:
    cases = []
    for window, overlap, maximum in [(80, 10, 120), (5, 2, 7), (3, 3, 3)]:
        service = HeuristicCodeChunker(window, overlap, maximum)
        for language, content in SOURCES:
            cases.append(
                {
                    "window": window, "overlap": overlap, "max": maximum,
                    "language": language, "content": content,
                    "chunks": [asdict(c) for c in service.chunk("f", content, language)],
                }
            )
    write("chunker", cases)


# -- paths and documents -----------------------------------------------------

PATHS = [
    "README.md", "readme", "sub/Readme.markdown", "docs/a.md", "docs/a.txt", "doc/B.MDX",
    "documentation/x/y.md", "openspec/changes/add-x/proposal.md", "specs/a.md", "changes/b.md",
    "CONTRIBUTING.md", "architecture.md", "SECURITY.md", "sub/SECURITY.md", "CHANGELOG.md",
    "ROADMAP.md", "notes.md", "a/notes.md", "guia/ação.md", ".md", "", "package.json",
    "web/package.json", "requirements.txt", "requirements-dev.txt", "Cargo.toml", "cargo.toml",
    "go.mod", "Dockerfile", "Dockerfile.dev", "x/docker-compose.prod.yml", "compose.coolify.yaml",
    "compose.yml", ".github/workflows/ci.yml", ".github/workflows/sub/ci.yaml",
    ".github/dependabot.yml", ".github/workflows/codeql.yml", "main.tf", "a/b.tfvars",
    "openapi.yaml", "alembic.ini", "justfile", "Makefile", "k8s/app.yaml", "K8S/app.yml",
    "k8s/app.YAML", "manifests/x.json", "src/main.cpp", "src/App.tsx", "a.b/noext", "x.PY",
    "x.unknown", ".env", ".env.local", "config/.env", "certs/server.pem", "id.key", "secrets/a.txt",
    "a/secrets/b.txt", "secrets", "node_modules/x/index.js", "dist/a", "x/__pycache__/y.pyc",
    "generated/deep/a.py", "vendor/lib/a.c", "/vendor/lib/a.c", "data/x/file.csv", "logs/a.log",
    "tests/a.py", "src/test_a.py", "src/a_test.go", "src/a.spec.ts", "src/__tests__/a.js",
    "contest/a.py", "LICENSE", "sub/LICENSE.txt", ".gitlab-ci.yml", "Jenkinsfile", "a[1].txt",
]  # fmt: skip
IGNORE_FILES = [
    None, "", "# comment\n\n  *.log  \nvendor/lib/\ngenerated/**\n", "data/**/file.csv\n!x\n",
    "*.[ch]pp\nsrc/?ain.cpp\n[!a]*.md\n", "a[1].txt\n[\n", "docs\u2028*.md\n",
]


def paths() -> None:
    write(
        "paths",
        [
            {
                "path": p,
                "is_documentation": document_classifier.is_documentation_path(p),
                "document_type": document_classifier.classify_document(p).value,
                "importance": file_importance.classify_importance(p),
                "language": file_importance.detect_language(p),
                "extension": file_importance.file_extension(p),
            }
            for p in PATHS
        ],
    )
    write(
        "path_policy",
        [
            {
                "ignore_file": text,
                "ignored": [p for p in PATHS if PathPolicy.from_ignore_file(text).is_ignored(p)],
                "paths": PATHS,
            }
            for text in IGNORE_FILES
        ],
    )
    service = RepositorySignalsService()
    write(
        "signals",
        [
            {"paths": group, "mode": mode.value, "signals": asdict(service.detect(group, mode))}
            for mode in IndexingMode
            for group in ([], PATHS, ["src/main.rs", "LICENSE"], ["Tests/a.py", "GEMFILE"])
        ],
    )


TEXTS = [
    "", "# Title\nbody", "no heading\n", "  # Indented \n", "## Second\n# First", "#NoSpace\n",
    "a\x0b# After VT\n", "a\u2028# After LS", "a\x85# After NEL", "a\x1c# After FS", "# \n# Next",
    "\u00a0# NBSP\u00a0", "# Título ção\n", "x\r\n# CRLF\r\n", "#  \ufeffBOM",
]


def documents() -> None:
    write(
        "titles",
        [{"content": t, "title": document_classifier.document_title("a/b.md", t)} for t in TEXTS],
    )
    long_line = "é" * 7000
    texts = [
        *TEXTS, "intro\n# A\none\n## B\ntwo\n#hash\n", f"# Big\n{long_line}\n", "# E\n\n\n# F\nx",
        "\n".join(["# H", *("word " * 30 for _ in range(100)), "# T", "end"]),
    ]
    write("markdown_chunks", [{"content": t, "chunks": _chunk_markdown(t)} for t in texts])


# -- secrets -----------------------------------------------------------------


def secrets() -> None:
    fake = "Ab1" * 12  # shaped like credentials, not real ones
    lines = [
        "", "hello world", "ghp" + "_" + fake, "x ghp" + "_" + "short", "github" + "_pat_" + "a1" * 30,
        "AKIA" + "ABCDEFGHIJ012345", "xAKIA" + "ABCDEFGHIJ012345",
        "-----BEGIN " + "RSA PRIVATE KEY-----", "-----BEGIN PUBLIC KEY-----",
        "xoxb" + "-1234567890-abc", "sk" + "-" + "a" * 24, "sk" + "-short",
        "eyJ" + "a" * 12 + ".eyJ" + "b" * 12 + "." + "c" * 12,
        "password = '" + "x" * 16 + "'", 'API-KEY: "' + "y" * 15 + '"', 'my_token="' + "z" * 20 + '"',
        "Secret := \"" + "w" * 20 + "\"", "'ABCDEFGHIJKLMNOPQRSTUVWXYZ012345'", "'" + "a" * 40 + "'",
        "'0123456789abcdef0123456789abcdef'", "éghp" + "_" + fake,
        "k = 'QWxhZGRpbjpvcGVuIHNlc2FtZQabcdEFGHijklMN0123'",
        "ok\x0bpassword = '" + "x" * 16 + "'", "a\u2028b\n\nAKIA" + "ABCDEFGHIJ012345",
        "ſecret = '" + "x" * 16 + "'", "to\u212aen = '" + "x" * 16 + "'",
    ]
    write(
        "secrets",
        [
            {"content": t, "findings": [asdict(f) for f in secret_scanner.scan_for_secrets(t)]}
            for t in [*lines, "\n".join(lines)]
        ],
    )


# -- openspec, relevance, names ----------------------------------------------


def openspec() -> None:
    listing = [
        "openspec/changes/add-x/proposal.md", "openspec/changes/add-x/specs/auth/spec.md",
        "openspec/changes/add-x/specs/readme.md", "openspec/changes/add-x/specs/api/spec.md",
        "openspec/changes/archive/2026-01-02-old/tasks.md", "openspec/changes/archive",
        "openspec/changes/archive/loose.md", "openspec/changes/loose.md", "changes/2026-02-03-y/a",
        "changes/z/design.md", "openspec/changes//odd", "other/changes/n/proposal.md",
    ]
    folders = openspec_parser.find_change_folders(listing)
    contents = {
        "openspec/changes/add-x/proposal.md": "# P é", "changes/z/design.md": "",
        "openspec/changes/archive/2026-01-02-old/tasks.md": "- [ ] t",
    }
    parsed = []
    for folder, change_id in folders.items():
        change = openspec_parser.parse_change(folder, change_id, listing, contents)
        parsed.append({**asdict(change), "content_hash": change.content_hash})
    write("openspec", [{
        "paths": listing, "contents": contents, "folders": list(folders.items()), "changes": parsed,
    }])


def text_rules() -> None:
    queries = ["", "the a of", "GPU backend", "how to add gpu-backend_v2 c++", "ação é", "İstanbul x1"]
    fields = [
        [None, None], ["GPU backend", ""], ["Add GPU", "backend for gpu backend"],
        ["ação", "gpu-backend_v2 and c++"], ["i̇stanbul", "x1"],
    ]
    write(
        "relevance",
        [
            {
                "query": q, "fields": f, "weights": w, "tokens": relevance.tokenize(q),
                "score": relevance.keyword_score(q, *f, weights=tuple(w) if w else None),
            }
            for q in queries for f in fields for w in (None, [2.0, 1.0], [0.0, 0.0])
        ],
    )
    names = ["a/b", "A-b/c.d_e-f", "-a/b", "a-/b", "a/b/c", "a", "", "a/", "é/b", "a/é", "a/b\n", "a/.."]

    def valid(name: str) -> bool:
        try:
            RepositoryFullName(name)
        except InvalidFullNameError:
            return False
        return True

    write("full_names", [{"value": n, "valid": valid(n)} for n in names])
    texts = ["", "hello world", "Hello, HELLO x1 é a", "one two three four two", "a b c"]
    write(
        "hash_embedding",
        [{"text": t, "dimensions": d, "vector": _hash_embedding(t, d)} for t in texts for d in (8, 64)],
    )


# -- metrics -----------------------------------------------------------------


def issue(number: int, **kw: object) -> Issue:
    return Issue(
        **{
            "id": NIL, "repository_id": NIL, "github_issue_id": number, "number": number,
            "title": f"Issue {number} é", "body": None, "state": IssueState.OPEN, "author": "ana",
            **kw,
        }
    )


def pull(number: int, **kw: object) -> PullRequest:
    return PullRequest(
        **{
            "id": NIL, "repository_id": NIL, "github_pr_id": number, "number": number,
            "title": f"PR {number}", "body": None, "state": PullRequestState.OPEN, "merged": False,
            "author": "ana", **kw,
        }
    )


def ago(**kw: float) -> datetime:
    return NOW - timedelta(**kw)


def metrics() -> None:
    issues = [
        issue(1, created_at=ago(days=100), updated_at=ago(days=31), labels=["bug", "ui"]),
        issue(2, created_at=ago(days=30, hours=23), labels=["bug"], assignees=["bia"]),
        issue(3, created_at=ago(days=31), assignees=["bia", "caio"]),
        issue(4),
        issue(5, state=IssueState.CLOSED, created_at=ago(days=9), closed_at=ago(days=2, seconds=1.5)),
        issue(6, state=IssueState.CLOSED, created_at=ago(days=5), closed_at=ago(days=1)),
        issue(7, state=IssueState.CLOSED, created_at=ago(days=5)),
        issue(8, created_at=ago(days=45, minutes=72), updated_at=ago(days=40)),
    ]
    groups = [[], issues, issues[:4], issues[4:6], issues[4:5]]
    write(
        "issue_metrics",
        [
            {"now": NOW, "issues": [asdict(i) for i in g],
             "metrics": asdict(IssueMetricsService().compute(g, NOW))}
            for g in groups
        ],
    )
    merged = {"state": PullRequestState.MERGED, "merged": True}
    prs = [
        pull(1, created_at=ago(days=60), updated_at=ago(days=50), additions=10),
        pull(2, created_at=ago(days=3), additions=11, author=None),
        pull(3, **merged, created_at=ago(days=9), merged_at=ago(days=8), reviewers=["bia", "caio"],
             first_review_at=ago(days=8, hours=12), additions=90, deletions=10),
        pull(4, **merged, created_at=ago(days=7), merged_at=ago(days=2, seconds=0.25),
             reviewers=["bia"], additions=400, deletions=101, author="bia"),
        pull(5, state=PullRequestState.CLOSED, created_at=ago(days=7), closed_at=ago(days=6), deletions=1001),
        pull(6, **merged, additions=1000),
        pull(7),
    ]
    write(
        "pr_metrics",
        [
            {"now": NOW, "pull_requests": [asdict(p) for p in g],
             "metrics": asdict(PullRequestMetricsService().compute(g, NOW))}
            for g in ([], prs, prs[:2], prs[2:4])
        ],
    )


def health() -> None:
    base = {
        "synced": True, "has_readme": True, "has_docs": True, "has_openspec": True, "merged_prs": 3,
        "median_merge_seconds": 86400.0, "merge_rate": 0.9, "median_issue_resolution_seconds": 864000.0,
        "open_issues": 10, "stale_issue_count": 1, "open_prs": 2, "stale_pr_count": 0,
        "last_activity": ago(days=3), "signals": RepositorySignals(has_ci=True, has_tests=True),
    }
    variants: list[dict] = [
        {}, {"synced": False}, {"has_readme": False, "has_docs": False, "has_openspec": False},
        {"merge_rate": None, "median_merge_seconds": None, "median_issue_resolution_seconds": None},
        {"open_issues": 0, "open_prs": 0, "stale_issue_count": 0},
        {"stale_issue_count": 6, "last_activity": ago(days=170)},
        {"last_activity": None, "signals": RepositorySignals()},
        {"signals": RepositorySignals(has_ci=False, has_tests=False), "last_activity": ago(days=400)},
        {"median_merge_seconds": 86400 * 11.0, "merge_rate": 1 / 3}, {"has_docs": False, "merge_rate": 0.0},
    ]
    service = RepositoryHealthService()
    cases = []
    for variant in variants:
        inputs = HealthInputs(**{**base, **variant})
        cases.append({"now": NOW, "inputs": asdict(inputs), "health": asdict(service.score(inputs, NOW))})
    write("health", cases)


def readiness() -> None:
    flags = [f for f in ReadinessInputs.__dataclass_fields__ if f.startswith("has_")]
    full = {**dict.fromkeys(flags, True), "closed_issues": 1, "merged_prs": 1, "open_critical_vulns": 0}
    variants: list[dict] = [{}, full, {**full, "open_critical_vulns": 2}, {**full, "open_critical_vulns": None}]
    variants += [{**full, f: v} for f in flags for v in (False, None)]
    variants += [
        {**full, "has_openspec": None, "has_adr": None}, {**full, "has_openspec": None, "has_adr": False},
        {**full, "has_dependabot": None, "has_security_scanning": None},
        {**full, "has_dependabot": False, "has_security_scanning": None},
        {**full, "open_issues": 4, "open_bugs": 1}, {**full, "open_issues": 5, "open_bugs": 1},
    ]
    write(
        "readiness",
        [
            {"inputs": asdict(i), "result": classify_readiness(i)}
            for i in (ReadinessInputs(**v) for v in variants)
        ],
    )


def delivery() -> None:
    series = [[], [5.0], [1.0, 2.0], [3.0, 1.0, 2.0, 10.0], [0.1, 0.2, 0.3], [86400.0 * d for d in range(40)]]
    write(
        "percentiles",
        [
            {"values": s, "percentiles": asdict(delivery_stats.percentiles(s)),
             "aging": delivery_stats.aging_buckets([v * 86400 for v in s])}
            for s in series
        ],
    )
    labels = [[["Bug"], ["type: feature"], [], ["wontfix"], ["Tech Debt", "bug"], ["documentation"]], []]
    write("work_mix", [{"labels": g, "mix": delivery_stats.work_mix(g)} for g in labels])
    authors = [{}, {"a": 0}, {"a": 5}, {"a": 1, "b": 1, "c": 1}, {"a": 5, "b": 3, "c": 2}]
    write(
        "author_rules",
        [
            {"counts": a, "bus_factor": delivery_stats.bus_factor(a),
             "concentration": intelligence_rules.reviewer_load_concentration(a)}
            for a in authors
        ],
    )
    write(
        "forecast",
        [
            {"open": n, "deltas": d, "forecast": asdict(delivery_stats.backlog_forecast(n, d))}
            for n in (0, 7) for d in ([], [1], [1, 2], [0, 0], [-1, 0], [3, 4, 4])
        ],
    )


# -- security ----------------------------------------------------------------


def security() -> None:
    secret = derive_signed_state_secret(KEY)
    expires = datetime(2100, 1, 1, tzinfo=UTC)
    write(
        "crypto",
        [
            {
                "key": KEY, "state_secret": secret, "empty_state_secret": derive_signed_state_secret(""),
                "expires_at": expires,
                "states": [
                    {"organization": o, "subject": s,
                     "token": signed_state.sign_state(secret, organization=o, subject=s, expires_at=expires)}
                    for o, s in [("acme", "u-1"), ("ação", "ü\"\\\n\x7f"), ("", "😀")]
                ],
                "encrypted": [
                    {"plaintext": p, "ciphertext": TokenEncryption(KEY).encrypt(p).decode()}
                    for p in ["", "example-token", "multi\nline é"]
                ],
                "api_keys": [
                    {"key": k, "hash": hash_api_key(k), "prefix": display_prefix(k)}
                    for k in ["mnem_" + "abc" * 14, "mnem_x", "é"]
                ],
                "webhook": {
                    "secret": "s\u00e9cret", "body": "{\"a\":1}",
                    "signature": webhook_signature.compute_signature("s\u00e9cret", b'{"a":1}'),
                },
            }
        ],
    )


def identities() -> None:
    callers: list[dict] = [
        {}, {"is_admin": True}, {"entitlements": {"mnemosyne"}}, {"entitlements": {"mnemosyne:Acme"}},
        {"entitlements": {"mnemosyne:Acme", "mnemosyne:b:c"}}, {"entitlements": {"mnemosynex"}},
        {"scopes": {"mnemosyne"}}, {"scopes": {"mnemosyne:admin"}}, {"audiences": {"mnemosyne"}},
        {"entitlements": {"mnemosyne"}, "authorized_org_logins": set()},
        {"entitlements": {"mnemosyne"}, "authorized_org_logins": {"acme"}},
        {"is_admin": True, "authorized_org_logins": {"acme"}},
    ]
    cases = []
    for kw in callers:
        c = CallerIdentity(
            subject="s", **{k: frozenset(v) if isinstance(v, set) else v for k, v in kw.items()}
        )
        orgs = c.allowed_organizations("mnemosyne")
        cases.append(
            {"caller": kw, "can_access": c.can_access("mnemosyne", "mnemosyne"),
             "can_administer": c.can_administer("mnemosyne:admin"), "organizations": orgs}
        )
    write("identities", cases)


def webhooks() -> None:
    events: list[tuple[str, dict]] = [
        ("push", {}), ("issues", {"issue": {"number": 3}}), ("issues", {}), ("issues", {"issue": {"number": 0}}),
        ("issue_comment", {"issue": {"number": 4, "pull_request": {}}}),
        ("issue_comment", {"issue": {"number": 4}}), ("pull_request", {"pull_request": {"number": 9}}),
        ("pull_request_review", {"issue": {"number": 5}}), ("pull_request", {"pull_request": 1}),
        ("repository", {"action": "deleted"}), ("repository", {"action": "renamed"}), ("repository", {}),
        ("installation", {}), ("installation_repositories", {}), ("star", {}),
    ]
    cases = []
    for name, payload in events:
        event = WebhookEvent("d", name, payload.get("action"), None, None, payload)
        cases.append({
            "event": name, "payload": payload, "intent": webhook_router.route(event).value,
            "issue_number": event.issue_number, "pull_request_number": event.pull_request_number,
        })
    write("webhooks", cases)


if __name__ == "__main__":
    for export in (
        chunker, paths, documents, secrets, openspec, text_rules, metrics, health, readiness,
        delivery, security, identities, webhooks,
    ):
        export()
