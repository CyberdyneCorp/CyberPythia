"""Invented GitHub repositories that exercise what the server derives from real ones."""

import random
from datetime import UTC, datetime, timedelta
from typing import Any

WORDS = [
    "auth",
    "token",
    "login",
    "deploy",
    "queue",
    "lock",
    "vector",
    "search",
    "sync",
    "issue",
    "kernel",
    "memory",
    "agent",
    "cache",
    "índice",
    "ação",
    "naïve",
    "日本",
    "parser",
    "🚀",
    "build",
    "release",
]
PEOPLE = ["alice", "bob", "carol", "dave", "erin", "dependabot[bot]"]
LABELS = ["bug", "feature", "enhancement", "security", "tech-debt", "documentation", "P1", "Área"]
# Assembled here, so that secret scanners do not report this file.
FAKE_SECRET = "AKIA" + "ABCDEFGH" * 2

PYTHON = '''import os


class Queue:
    """Holds jobs."""

    def push(self, job):
        self.jobs.append(job)


def run(queue):
    while queue.jobs:
        queue.jobs.pop()()
'''
TYPESCRIPT = """export interface Job { id: string }

export function schedule(job: Job): void {
  console.log(job.id)
}

export const later = async (job: Job) => schedule(job)
"""


class World:
    """The same repositories every time. Dates are relative to `now`."""

    def __init__(self, now: datetime | None = None):
        self.random = random.Random(7)
        self.now = (now or datetime.now(UTC)).replace(microsecond=0)

    def repositories(self) -> list[dict[str, Any]]:
        """Each with its GitHub answers and the indexing mode to select."""
        full = [
            self.repository(1, "acme/engine", "full_context", 60, 45, self.all_files()),
            self.repository(2, "acme/web", "code_context", 25, 30, self.some_files()),
            self.repository(3, "acme/docs-only", "docs_only", 4, 2, {"README.md": "# Docs\n"}),
            self.repository(4, "umbrella/Core", "project_intelligence", 12, 9, self.some_files()),
            self.repository(5, "umbrella/empty", "project_intelligence", 0, 0, {}),
        ]
        full[2]["repo"]["description"] = None
        full[4]["repo"]["archived"] = True
        return full

    def text(self, low: int, high: int) -> str:
        return " ".join(self.random.choices(WORDS, k=self.random.randint(low, high)))

    def ago(self, low: float, high: float) -> datetime:
        return self.now - timedelta(seconds=int(self.random.uniform(low, high) * 86400))

    def repository(
        self, number: int, name: str, mode: str, issues: int, pulls: int, files: dict[str, str]
    ) -> dict[str, Any]:
        tree = [
            {"type": "blob", "path": path, "sha": f"s{number}-{i}", "size": len(content.encode())}
            for i, (path, content) in enumerate(files.items())
        ]
        numbers = range(1, pulls + 1)
        pull_requests = [self.pull_request(number * 1000 + n, n) for n in numbers]
        return {
            "mode": mode,
            "repo": {
                "id": number,
                "full_name": name,
                "description": f"Does {self.text(2, 6)}",
                "visibility": "private" if number % 2 else "public",
                "default_branch": "main",
                "language": ["Python", "TypeScript", None][number % 3],
                "archived": False,
                "updated_at": iso(self.ago(0, 60)),
            },
            "tree": tree,
            "files": files,
            "issues": [self.issue(number * 1000 + n, pulls + n) for n in range(1, issues + 1)],
            "pulls": pull_requests,
            "reviews": {p["number"]: self.reviews(p) for p in pull_requests},
            "milestones": self.milestones() if issues else [],
            "alerts": self.alerts() if number == 1 else None,
        }

    def issue(self, id: int, number: int) -> dict[str, Any]:
        created = self.ago(1, 200)
        closed = self.random.random() < 0.6
        end = self.between(created)
        return {
            "id": id,
            "number": number,
            "title": f"{self.random.choice(['Fix', 'Add', 'BUG:', 'feat:'])} {self.text(2, 7)}",
            "body": self.random.choice([None, "", self.text(5, 80), "a\r\nb\u2028c " * 90]),
            "state": "closed" if closed else "open",
            "user": self.random.choice([None, {"login": self.random.choice(PEOPLE)}]),
            "labels": [{"name": n} for n in self.random.sample(LABELS, self.random.randint(0, 3))],
            "assignees": [{"login": p} for p in self.random.sample(PEOPLE, 2)][: number % 3],
            "milestone": {"title": "v1.0"} if number % 4 == 0 else None,
            "comments": self.random.randint(0, 9),
            "created_at": iso(created),
            "updated_at": iso(end),
            "closed_at": iso(end) if closed else None,
        }

    def pull_request(self, id: int, number: int) -> dict[str, Any]:
        created = self.ago(1, 200)
        end = self.between(created)
        fate = self.random.choice(["merged", "merged", "closed", "open"])
        return {
            "id": id,
            "number": number,
            "title": f"{self.random.choice(['fix:', 'feat:', 'chore(deps):', 'Refactor'])} "
            f"{self.text(2, 7)}",
            "body": self.random.choice([None, self.text(5, 60)]),
            "state": "open" if fate == "open" else "closed",
            "user": {"login": self.random.choice(PEOPLE)},
            "created_at": iso(created),
            "updated_at": iso(end),
            "closed_at": None if fate == "open" else iso(end),
            "merged_at": iso(end) if fate == "merged" else None,
            "changed_files": self.random.randint(1, 60),
            "additions": self.random.randint(0, 2000),
            "deletions": self.random.randint(0, 900),
        }

    def reviews(self, pull_request: dict[str, Any]) -> list[dict[str, Any]]:
        created = datetime.fromisoformat(pull_request["created_at"])
        return [
            {
                "user": {"login": person},
                "state": self.random.choice(["APPROVED", "CHANGES_REQUESTED", "COMMENTED"]),
                "submitted_at": iso(self.between(created)),
            }
            for person in self.random.sample(PEOPLE, self.random.randint(0, 3))
        ]

    def between(self, start: datetime) -> datetime:
        seconds = (self.now - start).total_seconds()
        return start + timedelta(seconds=int(seconds * self.random.random()))

    def milestones(self) -> list[dict[str, Any]]:
        due = [self.now - timedelta(days=5), self.now + timedelta(days=20), None]
        return [
            {
                "number": n,
                "title": f"v{n}.0",
                "state": "closed" if n == 3 else "open",
                "due_on": iso(date) if date else None,
                "open_issues": 3 % n,
                "closed_issues": n * 2,
                "updated_at": iso(self.now),
            }
            for n, date in enumerate(due, start=1)
        ]

    def alerts(self) -> list[dict[str, Any]]:
        return [
            {"number": n, "state": "open", "security_advisory": {"severity": severity}}
            for n, severity in enumerate(["high", "high", "low", "critical"])
        ]

    def some_files(self) -> dict[str, str]:
        return {
            "README.md": f"# Web\n\n{self.text(20, 60)}\n\n## Install\n\n{self.text(20, 60)}",
            "docs/architecture.md": f"# Architecture\n\n{self.text(300, 600)}",
            "src/app.ts": TYPESCRIPT,
            "src/queue.py": PYTHON,
            "package.json": '{"name": "web"}',
        }

    def all_files(self) -> dict[str, str]:
        change = "openspec/changes/add-cache"
        done = "openspec/changes/archive/2026-01-02-add-login"
        return self.some_files() | {
            "README.md": f"# Engine\r\n\r\n{self.text(20, 40)}\r\n",
            "docs/adr/0001-queue.md": f"# Use a queue\n\n{self.text(30, 90)}",
            "docs/untitled.md": self.text(30, 90),
            "docs/leak.md": f"# Setup\n\nkey {FAKE_SECRET}\n",
            "docs/long.md": f"# Long\n\n{self.text(4000, 5000)}",
            "CHANGELOG.md": "# Changelog\n\n## 1.0\n",
            "SECURITY.md": "# Security\n",
            f"{change}/proposal.md": f"# Proposal\n\n{self.text(30, 90)}",
            f"{change}/design.md": f"# Design\n\n{self.text(30, 90)}",
            f"{change}/tasks.md": "- [x] 1.1 First\n- [ ] 1.2 Second\n",
            f"{change}/specs/cache/spec.md": "## ADDED Requirements\n",
            f"{done}/proposal.md": "# Login\n",
            "openspec/specs/cache/spec.md": "# Cache\n",
            "src/settings.py": f'KEY = "{FAKE_SECRET}"\n',
            "src/naïve.py": "def naïve():\n    return 'ação'\n",
            "src/plain.txt": "\n".join(f"line {n}" for n in range(200)),
            "tests/test_queue.py": "def test_push():\n    assert True\n",
            "pyproject.toml": "[project]\nname = 'engine'\n",
            "Dockerfile": "FROM scratch\n",
            ".github/workflows/ci.yml": "on: push\n",
            "assets/logo.png": "not really",
            "node_modules/x/index.js": "module.exports = 1\n",
        }


def changed(world: dict[str, Any]) -> dict[str, Any]:
    """The repository some time later: files, issues and pull requests came, changed and went."""
    files = dict(world["files"])
    tree = [dict(entry) for entry in world["tree"]]
    issues = [dict(issue) for issue in world["issues"]]
    if "docs/architecture.md" in files:
        del files["docs/architecture.md"]
        files["src/queue.py"] = PYTHON.replace("def run", "def drain")
        files["docs/new.md"] = "# New\n\nA document that was added.\n"
        tree = [entry for entry in tree if entry["path"] != "docs/architecture.md"]
        for entry in tree:
            if entry["path"] == "src/queue.py":
                entry["sha"] += "-changed"
        tree.append({"type": "blob", "path": "docs/new.md", "sha": "new", "size": 40})
    if issues:
        issues[0] |= {"title": "Renamed", "state": "open", "closed_at": None}
        issues.append(issues[0] | {"id": issues[0]["id"] + 500, "number": 9000, "title": "Added"})
    return world | {"files": files, "tree": tree, "issues": issues, "pulls": world["pulls"][:-1]}


def iso(moment: datetime) -> str:
    return moment.strftime("%Y-%m-%dT%H:%M:%SZ")
