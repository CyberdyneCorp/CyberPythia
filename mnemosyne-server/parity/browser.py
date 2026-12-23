"""Run the Playwright suite of the web app against the Rust server, with invented data.

    uv run python ../mnemosyne-server/parity/browser.py [Playwright arguments]

The suite expects two repositories of the deployed server and a person who can sign in. Here both
come from a stand-in for GitHub and the identity provider. Needs PostgreSQL and object storage,
see `stack.py`, and a build of the web app.
"""

import asyncio
import os
import secrets
import subprocess
import sys
from typing import Any
from urllib.parse import urlencode

import httpx
import stack
from fastapi import FastAPI, Request
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import HTMLResponse, RedirectResponse
from world import World

WEB = stack.ROOT / "mnemosyne-web"
WEB_PORT = 58302
WEB_URL = f"http://localhost:{WEB_PORT}"
API_URL = f"http://localhost:{stack.NEW_API}"
DATABASE = "parity_browser"
SESSION = WEB / "e2e/.auth/user.json"
EMAIL, PASSWORD = "e2e@example.com", "correct horse"
# The identifiers that the suite opens.
IDS = {
    "CyberdyneCorp/CyberdyneAuth": "9dc307cb-880f-4edb-a0c3-a910cc419036",
    "CyberdyneCorp/CyberPythia": "02573958-e1bb-4f6a-adc2-4528bab2ceaf",
}
LOGIN = """<form method="post"><input type="email" name="email"><input type="password"
name="password"><button type="submit">Sign in</button></form>"""


class IdentityProvider(stack.GitHub):
    def build_app(self) -> FastAPI:
        app = super().build_app()
        app.add_middleware(CORSMiddleware, allow_origins=[WEB_URL], allow_headers=["*"])
        base = f"{self.issuer}/oauth2"

        @app.get("/.well-known/openid-configuration")
        def discovery() -> dict[str, Any]:
            return {
                "issuer": self.issuer,
                "authorization_endpoint": f"{base}/authorize",
                "token_endpoint": f"{base}/token",
                "jwks_uri": f"{self.issuer}/.well-known/jwks.json",
            }

        @app.get("/oauth2/authorize")
        def authorize(request: Request) -> RedirectResponse:
            return RedirectResponse(f"/login?{request.url.query}", 302)

        @app.get("/login")
        def login() -> HTMLResponse:
            return HTMLResponse(LOGIN)

        @app.post("/login")
        async def signed_in(request: Request) -> RedirectResponse:
            self.check(dict(await request.form()))
            query = request.query_params
            answer = urlencode({"code": secrets.token_hex(), "state": query["state"]})
            return RedirectResponse(f"{query['redirect_uri']}?{answer}", 303)

        @app.post("/oauth2/token")
        def token() -> dict[str, Any]:
            access = self.mint_token("e2e", is_admin=True)
            return {
                "access_token": access,
                "id_token": access,
                "refresh_token": secrets.token_hex(),
                "token_type": "Bearer",
                "expires_in": 3600,
            }

        @app.post("/api/v1/auth/login")
        async def api_login(request: Request) -> dict[str, str]:
            self.check(await request.json())
            return {"access_token": self.mint_token("e2e", is_admin=True)}

        return app

    def check(self, credentials: dict[str, Any]) -> None:
        assert (credentials["email"], credentials["password"]) == (EMAIL, PASSWORD)


def repositories() -> list[dict[str, Any]]:
    world = World()
    guide = "# Two-factor authentication\n\nThe login asks for a TOTP code of an authenticator.\n"
    auth, pythia = IDS
    return [
        world.repository(
            1, auth, "full_context", 30, 20, world.all_files() | {"docs/two-factor-auth.md": guide}
        ),
        world.repository(2, pythia, "code_context", 12, 9, world.some_files()),
    ]


async def fix_ids(github: IdentityProvider, worlds: list[dict[str, Any]]) -> None:
    """Add the repositories before they are discovered, because discovery keeps what it finds."""
    token = github.mint_token("e2e", is_admin=True)
    async with httpx.AsyncClient(headers={"Authorization": f"Bearer {token}"}) as api:
        body = {"token": "ghp_parity_token"}
        response = await api.post(f"{API_URL}/api/v1/github/connect", json=body)
        response.raise_for_status()
        connection = response.json()["id"]
    await stack.execute(
        DATABASE,
        *(
            "INSERT INTO repositories (id, connection_id, github_id, full_name, visibility,"
            " default_branch, archived, enabled, indexing_mode)"
            f" VALUES ('{IDS[w['repo']['full_name']]}', '{connection}', {w['repo']['id']},"
            f" '{w['repo']['full_name']}', 'private', 'main', false, false, 'docs_only')"
            for w in worlds
        ),
    )


async def prepare(github: IdentityProvider) -> None:
    worlds = repositories()
    github.fixture.update(owner="CyberdyneCorp", repos=[w["repo"] for w in worlds])
    await fix_ids(github, worlds)
    await stack.synchronize(github, stack.NEW_API, worlds)


def main() -> None:
    github = IdentityProvider(port=stack.GITHUB_PORT)
    github.start()
    saved = SESSION.read_bytes() if SESSION.exists() else None
    try:
        asyncio.run(stack.create(DATABASE))
        variables = stack.environment(github, DATABASE, stack.NEW_API, stack.NEW_MCP) | {
            "WEB_PORT": str(WEB_PORT),
            "PUBLIC_API_BASE_URL": API_URL,
            "CORS_ALLOWED_ORIGINS": WEB_URL,
        }
        with stack.running(stack.rust(variables, "api,worker,web")):
            asyncio.run(prepare(github))
            suite = os.environ | {
                "E2E_WEB_URL": WEB_URL,
                "E2E_API_URL": API_URL,
                "E2E_AUTH_URL": github.issuer,
                "E2E_USER_EMAIL": EMAIL,
                "E2E_USER_PASSWORD": PASSWORD,
            }
            command = ["npx", "playwright", "test", *sys.argv[1:]]
            status = subprocess.run(command, cwd=WEB, env=suite, check=False).returncode
    finally:
        github.stop()
        if saved is not None:
            SESSION.write_bytes(saved)
    sys.exit(status)


if __name__ == "__main__":
    main()
