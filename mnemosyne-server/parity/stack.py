"""Run the Python release next to another server on copies of one database, and compare them.

Run from `mnemosyne-backend/`:

    uv run python ../mnemosyne-server/parity/stack.py python            # Python with itself
    uv run python ../mnemosyne-server/parity/stack.py rust              # REST and MCP
    uv run python ../mnemosyne-server/parity/stack.py rust --rest-only
    uv run python ../mnemosyne-server/parity/stack.py sync              # what both workers store

The repositories of `world.py` are synchronized once by the Python worker. PostgreSQL and
the object storage must be running, at `PARITY_POSTGRES` and `PARITY_OBJECT_STORAGE`. Redis is
started here.
"""

import argparse
import asyncio
import hashlib
import json
import os
import random
import socket
import subprocess
import sys
import tempfile
import time
from collections.abc import Iterator
from contextlib import contextmanager
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any
from uuid import uuid4

import asyncpg
import httpx

ROOT = Path(__file__).parents[2]
BACKEND = ROOT / "mnemosyne-backend"
BINARY = ROOT / "mnemosyne-server/target/debug/mnemosyne"
sys.path[:0] = [str(BACKEND), str(Path(__file__).parent)]

from compare import Report, compare  # noqa: E402
from fastapi import FastAPI, Response  # noqa: E402
from minio import Minio  # noqa: E402
from sqlalchemy import text  # noqa: E402
from sqlalchemy.ext.asyncio import create_async_engine  # noqa: E402
from stored import stored  # noqa: E402
from world import World, changed  # noqa: E402

from app.infrastructure.persistence.models import Base  # noqa: E402
from tests.bdd.mock_services import MockServices  # noqa: E402

POSTGRES = os.environ.get("PARITY_POSTGRES", "mnemosyne:mnemosyne@127.0.0.1:55433")
OBJECT_STORAGE = os.environ.get("PARITY_OBJECT_STORAGE", "127.0.0.1:55900")
REDIS_PORT = 56379
GITHUB_PORT = 58765
OLD_API, OLD_MCP, NEW_API, NEW_MCP = 58001, 58101, 58002, 58102
SEED, OLD, NEW = "parity_seed", "parity_old", "parity_new"


class GitHub(MockServices):
    def build_app(self) -> FastAPI:
        app = super().build_app()

        @app.get("/github/repos/{owner}/{name}/dependabot/alerts")
        def alerts(owner: str, name: str) -> object:
            found = self.fixture.get("alerts")
            return Response(status_code=403) if found is None else found

        return app


def bucket(database: str) -> str:
    return database.replace("_", "-")


def environment(github: GitHub, database: str, api: int, mcp: int) -> dict[str, str]:
    return {
        "PATH": os.environ["PATH"],
        "HOME": os.environ["HOME"],
        "APP_ENV": "test",
        "DATABASE_URL": f"postgresql+asyncpg://{POSTGRES}/{database}",
        "REDIS_URL": f"redis://127.0.0.1:{REDIS_PORT}/0",
        "MINIO_ENDPOINT": OBJECT_STORAGE,
        "MINIO_ACCESS_KEY": "mnemosyne",
        "MINIO_SECRET_KEY": "mnemosyne-secret",
        "MINIO_BUCKET": bucket(database),
        "CYBERDYNEAUTH_ISSUER": github.issuer,
        "CYBERDYNEAUTH_TOKEN_ISSUER": github.issuer,
        "AUTH_FORCE_INTROSPECT_ADMIN": "false",
        "GITHUB_API_BASE_URL": github.github_base,
        "TOKEN_ENCRYPTION_KEY": "8Fbp2VYZbYSbi77Yv6y0kJ0hE-pO_TB0aq1V1jXcCAU=",
        "RATE_LIMIT_ENABLED": "false",
        "API_PORT": str(api),
        "MCP_PORT": str(mcp),
    }


# -- processes --


@contextmanager
def running(*commands: tuple[list[str], dict[str, str], int | None]) -> Iterator[None]:
    """Run commands until the block ends. Each is ready once it listens on its port."""
    logs = Path(tempfile.mkdtemp(prefix="parity-"))
    print(f"logs: {logs}", flush=True)
    started = []
    try:
        for number, (command, variables, _) in enumerate(commands):
            log = (logs / f"{number}-{Path(command[0]).name}.log").open("w")
            started.append(
                subprocess.Popen(command, cwd=BACKEND, env=variables, stdout=log, stderr=log)
            )
        for process, (command, _, port) in zip(started, commands, strict=True):
            if port:
                wait_for(port, process, command)
        yield
    finally:
        for process in started:
            process.terminate()
        for process in started:
            process.wait(timeout=30)


def wait_for(port: int, process: subprocess.Popen[bytes], command: list[str]) -> None:
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline and process.poll() is None:
        with socket.socket() as probe:
            if probe.connect_ex(("127.0.0.1", port)) == 0:
                return
        time.sleep(0.1)
    raise RuntimeError(f"{command} does not listen on port {port}")


def python_api(variables: dict[str, str]) -> tuple[list[str], dict[str, str], int]:
    port = variables["API_PORT"]
    return (
        [sys.executable, "-m", "uvicorn", "app.main:app", "--port", port],
        variables,
        int(port),
    )


def python_mcp(variables: dict[str, str]) -> tuple[list[str], dict[str, str], int]:
    return (
        [sys.executable, "-m", "app.interfaces.mcp.server"],
        variables,
        int(variables["MCP_PORT"]),
    )


def python_worker(variables: dict[str, str]) -> tuple[list[str], dict[str, str], None]:
    worker = "app.infrastructure.queue.worker.WorkerSettings"
    return [sys.executable, "-m", "arq", worker], variables, None


def rust(variables: dict[str, str], roles: str) -> tuple[list[str], dict[str, str], int]:
    port = "API_PORT" if "api" in roles else "MCP_PORT"
    return [str(BINARY), "serve", "--role", roles], variables, int(variables[port])


# -- the database --


async def execute(database: str, *statements: str) -> None:
    connection = await asyncpg.connect(f"postgresql://{POSTGRES}/{database}")
    try:
        for statement in statements:
            await connection.execute(statement)
    finally:
        await connection.close()


async def create(database: str, template: str = "template1") -> None:
    await execute(
        "postgres",
        f"DROP DATABASE IF EXISTS {database} WITH (FORCE)",
        f"CREATE DATABASE {database} TEMPLATE {template}",
    )


async def create_python_schema(database: str) -> None:
    """The Python migrations fail on an empty database, because the first one creates all tables."""
    engine = create_async_engine(f"postgresql+asyncpg://{POSTGRES}/{database}")
    async with engine.begin() as connection:
        await connection.execute(text("CREATE EXTENSION IF NOT EXISTS vector"))
        await connection.run_sync(Base.metadata.create_all)
    await engine.dispose()
    await execute(
        database,
        "CREATE TABLE alembic_version (version_num varchar(32) PRIMARY KEY)",
        "INSERT INTO alembic_version VALUES ('0010')",
    )


async def synchronize(github: GitHub, port: int, worlds: list[dict[str, Any]]) -> None:
    """Connect, select and sync every repository of the world through the API."""
    github.fixture.update(owner="acme", repos=[w["repo"] for w in worlds])
    headers = {"Authorization": f"Bearer {github.mint_token('parity-admin', is_admin=True)}"}
    base = f"http://127.0.0.1:{port}/api/v1"
    async with httpx.AsyncClient(base_url=base, headers=headers, timeout=60) as api:

        async def call(method: str, path: str, body: object = None) -> object:
            response = await api.request(method, path, json=body)
            response.raise_for_status()
            return response.json()

        connection = await call("POST", "/github/connect", {"token": "ghp_parity_token"})
        found = await call("POST", f"/repos/discover/{connection['id']}")
        ids = {r["full_name"]: r["id"] for r in found}
        for world in worlds:
            root = f"/repos/{ids[world['repo']['full_name']]}"
            await call("PATCH", root, {"enabled": True, "indexing_mode": world["mode"]})
            github.fixture.update(world)
            queued = job = await call("POST", f"{root}/sync")
            # Until the sync starts, the status is that of the one before.
            while job["id"] != queued["id"] or job["status"] in {"pending", "running"}:
                await asyncio.sleep(0.2)
                job = await call("GET", f"{root}/sync-status")
            print(f"{world['repo']['full_name']}: {job['status']}", flush=True)
        # Found, but never selected.
        github.fixture["repos"].append(worlds[0]["repo"] | {"id": 99, "full_name": "acme/disabled"})
        await call("POST", f"/repos/discover/{connection['id']}")


async def add_history() -> None:
    """What only accumulates over time: snapshots, memories, keys, runs and deliveries."""
    connection = await asyncpg.connect(f"postgresql://{POSTGRES}/{SEED}")
    now, chance = datetime.now(UTC).replace(microsecond=0), random.Random(3)
    try:
        ids = [
            r["id"]
            for r in await connection.fetch("SELECT id FROM repositories ORDER BY full_name")
        ]
        for repository in ids:
            for day in range(1, 90, 4):
                moment = now - timedelta(days=day, microseconds=day * 1000)
                await connection.execute(
                    "INSERT INTO repository_metrics_snapshots VALUES"
                    " ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
                    uuid4(), repository, moment.date(), moment, *chance.choices(range(40), k=4),
                    chance.uniform(1e3, 1e6), chance.choice([None, chance.uniform(0, 100)]),
                )  # fmt: skip
                await connection.execute(
                    "INSERT INTO repository_readiness_snapshots VALUES ($1, $2, $3, $4, $5)",
                    uuid4(), repository, moment.date(), moment,
                    chance.choice(["PoC", "MVP", "PRD"]),
                )  # fmt: skip
        memories = [(ids[0], None, "note"), (ids[0], None, "decision"), (None, "acme", "note")]
        for number, (repository, organization, kind) in enumerate(memories):
            await connection.execute(
                "INSERT INTO agent_memories (id, repository_id, organization, kind, content,"
                " author, created_at) VALUES ($1, $2, $3, $4, $5, 'parity', $6)",
                uuid4(), repository, organization, kind, f"run ação {number}",
                now - timedelta(hours=number, microseconds=number),
            )  # fmt: skip
            await connection.execute(
                "INSERT INTO api_keys (id, label, prefix, key_hash, created_by, created_at,"
                " revoked, expires_at, allowed_organizations)"
                " VALUES ($1, $2, 'mnem_abc', $3, 'x', $4, $5, $6, $7)",
                uuid4(), f"key {number}", hashlib.sha256(bytes([number])).hexdigest(),
                now - timedelta(days=number), number == 1, now if number else None,
                json.dumps(["acme"]) if number else None,
            )  # fmt: skip
            await connection.execute(
                "INSERT INTO webhook_deliveries VALUES ($1, $2, 'push', $3, 'acme/web', $4, $5)",
                uuid4(), f"delivery-{number}", None if number else "opened", "processed",
                now - timedelta(minutes=number, microseconds=number),
            )  # fmt: skip
            await connection.execute(
                "INSERT INTO sync_run_history VALUES ($1, 'scheduler', $2, $3, 1, 2, 3, 4, 5, 6)",
                uuid4(), now - timedelta(days=number, seconds=9), now - timedelta(days=number),
            )  # fmt: skip
    finally:
        await connection.close()


async def build_seed(github: GitHub) -> None:
    await create(SEED)
    await create_python_schema(SEED)
    variables = environment(github, SEED, OLD_API, OLD_MCP)
    with running(python_api(variables), python_worker(variables)):
        await synchronize(github, OLD_API, World().repositories())
    await add_history()


async def compare_syncs(github: GitHub) -> Report:
    """Sync the same repositories twice with each release, and compare what is stored."""
    first = World().repositories()
    contents = []
    for database, port in ((OLD, OLD_API), (NEW, NEW_API)):
        await create(database)
        variables = environment(github, database, port, port + 100)
        if database == OLD:
            await create_python_schema(OLD)
            servers = [python_api(variables), python_worker(variables)]
        else:
            servers = [rust(variables, "api,worker")]
        with running(*servers):
            await synchronize(github, port, first)
            await synchronize(github, port, [changed(world) for world in first])
        url = f"postgresql://{POSTGRES}/{database}"
        storage = Minio(OBJECT_STORAGE, "mnemosyne", "mnemosyne-secret", secure=False)
        contents.append(await stored(url, storage, bucket(database)))
    report = Report()
    for name, old in contents[0].items():
        report.add(name, {"rows": old}, {"rows": contents[1][name]})
    print({name: len(rows) for name, rows in contents[0].items() if rows})
    return report


# -- command --


async def run(options: argparse.Namespace, github: GitHub) -> int:
    if options.other == "sync":
        report = await compare_syncs(github)
        report.print(options.show)
        return 1 if report.different else 0
    if not options.keep_seed:
        await build_seed(github)
    await create(OLD, SEED)
    await create(NEW, SEED)
    if options.change:
        await execute(NEW, options.change)
    old = environment(github, OLD, OLD_API, OLD_MCP)
    new = environment(github, NEW, NEW_API, NEW_MCP)
    servers = [python_api(old)]
    if not options.rest_only:
        servers.append(python_mcp(old))
    if options.other == "python":
        servers += [python_api(new)] + ([] if options.rest_only else [python_mcp(new)])
    else:
        servers.append(rust(new, "api" if options.rest_only else "api,mcp"))
    with running(*servers):
        token = github.mint_token("parity-admin", is_admin=True)
        url = "http://127.0.0.1:{}".format
        mcp = [] if options.rest_only else [url(OLD_MCP), url(NEW_MCP)]
        rest = [url(OLD_API), url(NEW_API)]
        report = await compare(rest, mcp, token, options.repositories)
    report.print(options.show)
    return 1 if report.different else 0


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.partition("\n")[0])
    parser.add_argument("other", choices=["python", "rust", "sync"])
    parser.add_argument("--rest-only", action="store_true")
    parser.add_argument("--keep-seed", action="store_true", help="do not synchronize again")
    parser.add_argument("--repositories", type=int, default=25, help="how many to ask about")
    parser.add_argument("--change", help="SQL to run on the second copy, to see it reported")
    parser.add_argument("--show", type=int, default=40, help="how many differences to print")
    options = parser.parse_args()
    redis = ["docker", "run", "--rm", "-d", "-p", f"127.0.0.1:{REDIS_PORT}:6379", "redis:7-alpine"]
    container = subprocess.check_output(redis, text=True).strip()
    github = GitHub(port=GITHUB_PORT)
    github.start()
    try:
        status = asyncio.run(run(options, github))
    finally:
        github.stop()
        subprocess.run(["docker", "stop", "-t", "1", container], check=True, capture_output=True)
    sys.exit(status)


if __name__ == "__main__":
    main()
