"""What a server has stored, in a form that two servers can be compared by."""

import json
import re
from typing import Any

import asyncpg
from minio import Minio

# Tables that exist in one release only, or hold random or secret values.
SKIPPED = {
    "alembic_version", "_sqlx_migrations", "jobs", "daily_runs", "audit_log",
    "oauth_clients", "oauth_sign_ins", "oauth_grants", "oauth_tokens",
}  # fmt: skip
# When the server did something. All other times come from GitHub.
CLOCK = {
    "captured_at", "captured_on", "computed_at", "last_seen_at", "last_synced_at",
    "started_at", "finished_at", "content_captured_at", "encrypted_token",
}  # fmt: skip
UUID = re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")


async def stored(url: str, storage: Minio, bucket: str) -> dict[str, list[Any]]:
    """The rows of every table and the stored objects, each in a fixed order."""
    connection = await asyncpg.connect(url)
    try:
        names = await names_of_ids(connection)
        tables = await connection.fetch(
            "SELECT table_name AS name FROM information_schema.tables"
            " WHERE table_schema = 'public' ORDER BY 1"
        )
        found = {}
        for table in (row["name"] for row in tables):
            if table not in SKIPPED:
                records = await connection.fetch(f'SELECT to_jsonb(t) AS row FROM "{table}" t')
                rows = [json.loads(record["row"]) for record in records]
                found[table] = in_order(comparable(table, row, names) for row in rows)
    finally:
        await connection.close()
    found["objects"] = in_order(objects(storage, bucket, names))
    return found


async def names_of_ids(connection: asyncpg.Connection) -> dict[str, str]:
    """Identifiers are random, so rows are named by what they stand for."""
    rows = await connection.fetch(
        "SELECT id::text, full_name AS name FROM repositories"
        " UNION ALL SELECT id::text, owner FROM github_connections"
        " UNION ALL SELECT d.id::text, r.full_name || ':' || d.path"
        "   FROM documents d JOIN repositories r ON r.id = d.repository_id"
        " UNION ALL SELECT f.id::text, r.full_name || ':' || f.path"
        "   FROM source_files f JOIN repositories r ON r.id = f.repository_id"
    )
    return {row["id"]: row["name"] for row in rows}


def comparable(table: str, row: dict[str, Any], names: dict[str, str]) -> dict[str, Any]:
    if table == "github_connections":
        row |= {"created_at": None, "updated_at": None}
    kept = {k: v for k, v in row.items() if k != "id" and k not in CLOCK}
    if isinstance(kept.get("embedding"), str):
        kept["embedding"] = [round(x, 5) for x in json.loads(kept["embedding"])]
    return json.loads(named(json.dumps(kept), names))


def named(text: str, names: dict[str, str]) -> str:
    return UUID.sub(lambda match: names.get(match[0], "(random)"), text)


def objects(storage: Minio, bucket: str, names: dict[str, str]) -> list[dict[str, Any]]:
    found = []
    for item in storage.list_objects(bucket, recursive=True):
        response = storage.get_object(bucket, item.object_name)
        try:
            content = json.loads(response.read())
        finally:
            response.close()
            response.release_conn()
        found.append({"key": named(item.object_name, names), "content": content})
    return found


def in_order(rows: Any) -> list[Any]:
    return sorted(rows, key=lambda row: json.dumps(row, sort_keys=True))
