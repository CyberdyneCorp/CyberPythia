"""Measure the memory of the server image while it syncs large repositories.

    docker build -t mnemosyne:dev ..
    uv run python ../mnemosyne-server/parity/memory.py [--minutes 10] [--image mnemosyne:dev]

The reference data set of the `server-runtime` spec: eight repositories in `full_context` mode, each
with 3000 files (15 MB), 2000 issues and 1000 pull requests. All are queued at once, so the maximum
number of syncs runs. Needs PostgreSQL and object storage, see `stack.py`, and Docker Desktop.
"""

import argparse
import asyncio
import json
import subprocess
import sys
import time
from typing import Any

import httpx
import stack
from fastapi import FastAPI, Request, Response
from world import PYTHON, World

REPOSITORIES, FILES, ISSUES, PULLS = 8, 3000, 2000, 1000
DATABASE = "parity_memory"
NAME = "mnemosyne-memory"
HOST = "host.docker.internal"
API = f"http://127.0.0.1:{stack.NEW_API}/api/v1"
# From the spec, in MiB.
IDLE, SYNCING, AFTERWARDS = 100, 256, 150


class LargeGitHub(stack.GitHub):
    """Serves the same content for every repository, in pages like GitHub."""

    def __init__(self, port: int) -> None:
        super().__init__(port)
        self.issuer = f"http://{HOST}:{port}"
        self.github_base = f"{self.issuer}/github"

    def build_app(self) -> FastAPI:
        app = FastAPI()
        listings = {"issues": "issues", "pulls": "pulls"}

        @app.get("/github/repos/{owner}/{name}/{listing}")
        def page(listing: str, request: Request) -> Response:
            items = self.fixture.get(listings.get(listing, "milestones"), [])
            number = int(request.query_params.get("page", 1))
            size = int(request.query_params.get("per_page", 30))
            headers = {}
            if number * size < len(items):
                following = request.url.include_query_params(page=number + 1)
                headers["Link"] = f'<{following}>; rel="next"'
            content = json.dumps(items[(number - 1) * size : number * size])
            return Response(content, media_type="application/json", headers=headers)

        app.mount("/", super().build_app())
        return app


def large_world() -> dict[str, Any]:
    world = World()
    function = PYTHON + "\n".join(f"    # step {n}: {world.text(6, 12)}" for n in range(70))
    files = {f"src/module_{n}.py": f"# {n}\n{function}" for n in range(FILES - 100)}
    files |= {f"docs/page_{n}.md": f"# Page {n}\n\n{world.text(700, 900)}" for n in range(100)}
    content = world.repository(1, "acme/large", "full_context", ISSUES, PULLS, files)
    names = [content["repo"] | {"id": n, "full_name": f"acme/large-{n}"} for n in range(1, 9)]
    size = sum(len(text.encode()) for text in files.values()) / 1e6
    print(f"{REPOSITORIES} repositories, each {len(files)} files with {size:.0f} MB", flush=True)
    return content | {"owner": "acme", "repos": names}


def resident(field: str = "VmRSS") -> float:
    """Of the process, in MiB. `VmHWM` is the highest value so far."""
    command = ["docker", "run", "--rm", f"--pid=container:{NAME}", "alpine:3", "cat"]
    status = subprocess.check_output([*command, "/proc/1/status"], text=True)
    line = next(line for line in status.splitlines() if line.startswith(field))
    return int(line.split()[1]) / 1024


def start(github: LargeGitHub, image: str) -> None:
    variables = stack.environment(github, DATABASE, 8000, 8100) | {
        "DATABASE_URL": f"postgresql://{stack.POSTGRES}/{DATABASE}".replace("127.0.0.1", HOST),
        "MINIO_ENDPOINT": stack.OBJECT_STORAGE.replace("127.0.0.1", HOST),
        "SCHEDULED_SYNC_ENABLED": "false",
    }
    given = [f"--env={k}={v}" for k, v in variables.items() if k not in {"PATH", "HOME"}]
    port = f"--publish=127.0.0.1:{stack.NEW_API}:8000"
    subprocess.run(
        ["docker", "run", "-d", "--name", NAME, "--memory=512m", port, *given, image],
        check=True,
        capture_output=True,
    )


async def slowest_health(stop: asyncio.Event) -> float:
    slowest = 0.0
    async with httpx.AsyncClient(timeout=30) as client:
        while not stop.is_set():
            started = time.monotonic()
            (await client.get(f"{API}/health")).raise_for_status()
            slowest = max(slowest, time.monotonic() - started)
            await asyncio.sleep(0.25)
    return slowest


async def sync_all(api: httpx.AsyncClient) -> None:
    async def call(method: str, path: str, body: Any = None) -> Any:
        response = await api.request(method, f"{API}{path}", json=body)
        response.raise_for_status()
        return response.json()

    connection = await call("POST", "/github/connect", {"token": "ghp_parity_token"})
    ids = [r["id"] for r in await call("POST", f"/repos/discover/{connection['id']}")]
    for id in ids:
        await call("PATCH", f"/repos/{id}", {"enabled": True, "indexing_mode": "full_context"})
        await call("POST", f"/repos/{id}/sync")
    pending = set(ids)
    while pending:
        await asyncio.sleep(1)
        for id in list(pending):
            job = await call("GET", f"/repos/{id}/sync-status")
            if job["status"] not in {"pending", "running"}:
                assert job["status"] == "succeeded", job
                pending.remove(id)


async def measure(github: LargeGitHub, wait: float) -> dict[str, tuple[float, float]]:
    headers = {"Authorization": f"Bearer {github.mint_token('memory', is_admin=True)}"}
    async with httpx.AsyncClient(headers=headers, timeout=60) as api:
        for _ in range(60):
            try:
                await api.get(f"{API}/health")
                break
            except httpx.TransportError:
                await asyncio.sleep(0.5)
        await asyncio.sleep(wait)
        idle = resident()
        print(f"idle: {idle:.0f} MiB", flush=True)
        stop, started = asyncio.Event(), time.monotonic()
        health = asyncio.create_task(slowest_health(stop))
        await sync_all(api)
        stop.set()
        peak = resident("VmHWM")
        print(f"syncs: {time.monotonic() - started:.0f} s, then {resident():.0f} MiB", flush=True)
    await asyncio.sleep(wait)
    return {
        "idle MiB": (idle, IDLE),
        "highest MiB during syncs": (peak, SYNCING),
        "MiB afterwards": (resident(), AFTERWARDS),
        "slowest health check in s": (await health, 1),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.partition("\n")[0])
    parser.add_argument("--minutes", type=float, default=10, help="wait before measuring idle use")
    parser.add_argument("--image", default="mnemosyne:dev")
    options = parser.parse_args()
    github = LargeGitHub(stack.GITHUB_PORT)
    github.fixture.update(large_world())
    github.start()
    try:
        asyncio.run(stack.create(DATABASE))
        start(github, options.image)
        results = asyncio.run(measure(github, options.minutes * 60))
    finally:
        github.stop()
        logs = subprocess.run(["docker", "logs", "--tail", "5", NAME], capture_output=True)
        subprocess.run(["docker", "rm", "-f", NAME], capture_output=True)
        print(logs.stdout.decode()[-1500:])
    for name, (value, limit) in results.items():
        print(f"{name}: {value:.2f} (limit {limit})")
    sys.exit(any(value >= limit for value, limit in results.values()))


if __name__ == "__main__":
    main()
