"""Snapshot the Python release's public contracts: OpenAPI, MCP tools, settings.

Run from `mnemosyne-backend/`:  uv run python ../mnemosyne-server/parity/export_contracts.py
"""

import asyncio
import json
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path.cwd()))
# Placeholders: building the app needs parseable values but connects to nothing.
os.environ["DATABASE_URL"] = "postgresql+asyncpg://user:unused@localhost:1/unused"
os.environ["TOKEN_ENCRYPTION_KEY"] = "8Fbp2VYZbYSbi77Yv6y0kJ0hE-pO_TB0aq1V1jXcCAU="
os.environ["MCP_OAUTH_ENABLED"] = "false"

from app.config import Settings
from app.interfaces.mcp.server import build_mcp
from app.main import app

OUT = Path(__file__).parent / "contracts"


def write(name: str, value: object) -> None:
    OUT.mkdir(exist_ok=True)
    (OUT / name).write_text(json.dumps(value, indent=1, sort_keys=True) + "\n")


async def mcp_tools() -> list[dict]:
    tools = await build_mcp().list_tools()
    listed = [
        t.to_mcp_tool().model_dump(mode="json", by_alias=True, exclude_none=True) for t in tools
    ]
    return sorted(listed, key=lambda t: t["name"])


def settings() -> dict[str, object]:
    return {
        name.upper(): {"type": str(f.annotation), "default": f.default}
        for name, f in Settings.model_fields.items()
    }


if __name__ == "__main__":
    write("openapi.json", app.openapi())
    write("mcp_tools.json", asyncio.run(mcp_tools()))
    write("settings.json", settings())
