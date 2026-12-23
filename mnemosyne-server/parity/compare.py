"""Send the same requests to two servers and report every difference in their answers.

    python compare.py --rest http://old:8000 http://new:8000 --mcp http://old:8100 http://new:8100

`COMPARE_TOKEN` is the bearer token. Requests only read, although both servers write audit entries
and cached context packs. The values of parameters come from what the old server returns.

Exits with 1 if there is a difference that `docs/compatibility.md` does not list.
"""

import argparse
import asyncio
import json
import math
import os
import re
import sys
from collections.abc import Awaitable, Callable, Iterator
from pathlib import Path
from typing import Any

import httpx
from fastmcp import Client
from fastmcp.client.auth import BearerAuth

CONTRACTS = Path(__file__).parent / "contracts"
UNKNOWN_ID = "00000000-0000-4000-8000-000000000000"
QUERIES = ["login token", "naïve ação", "run"]
# Different for each request or each server.
VOLATILE = {"correlation_id"}
VOLATILE_IN_PACKS = {"id", "created_at"}
# The health score falls a little every second after the last activity.
CLOCK_TOLERANCE = 1e-4
# `stack.py sync` syncs with one server after the other, and ages are stored.
SECONDS_BETWEEN_SYNCS = 120

Json = Any
Parameters = dict[str, Json]


# -- comparing --


def differences(old: Json, new: Json, path: str = "$") -> Iterator[str]:
    """Where two JSON values differ. `1` and `1.0` are different, the order of fields is not."""
    if type(old) is not type(new):
        yield f"{path}: {short(old)} became {short(new)}"
    elif isinstance(old, dict):
        for key in old.keys() | new.keys():
            if key not in new:
                yield f"{path}.{key}: missing, was {short(old[key])}"
            elif key not in old:
                yield f"{path}.{key}: added, is {short(new[key])}"
            else:
                yield from differences(old[key], new[key], f"{path}.{key}")
    elif isinstance(old, list):
        if len(old) != len(new):
            yield f"{path}: {len(old)} items became {len(new)}"
        for index, (left, right) in enumerate(zip(old, new, strict=False)):
            yield from differences(left, right, f"{path}[{index}]")
    elif not is_same(old, new, path):
        yield f"{path}: {short(old)} became {short(new)}"


def is_same(old: Json, new: Json, path: str) -> bool:
    if isinstance(old, float):
        tolerance = 1e-12
        if re.search(r"\.components\[\d+\]\.score$", path):
            tolerance = CLOCK_TOLERANCE
        elif re.search(r"^\$\.rows\[\d+\]\.issue_metrics\.open_age_seconds_avg$", path):
            tolerance = SECONDS_BETWEEN_SYNCS
        return math.isclose(old, new, rel_tol=1e-12, abs_tol=tolerance)
    return old == new


def short(value: Json) -> str:
    text = json.dumps(value, ensure_ascii=False)
    return text if len(text) <= 100 else f"{text[:100]}…"


def without(value: Json, names: set[str]) -> Json:
    if isinstance(value, dict):
        return {k: without(v, names) for k, v in value.items() if k not in names}
    if isinstance(value, list):
        return [without(item, names) for item in value]
    return value


def ranked(value: Json) -> Json:
    """Search results with a fixed order among equal scores, which the database does not define.

    Results as bad as the last one are reduced to their score: others may have been cut off.
    """
    if isinstance(value, dict):
        return {k: ranked(v) for k, v in value.items()}
    if not isinstance(value, list):
        return value
    if not value or not all(isinstance(v, dict) and {"path", "score"} <= v.keys() for v in value):
        return [ranked(item) for item in value]

    def score(item: Json) -> float:
        return round(item["score"], 9)

    found = sorted(value, key=lambda item: (-score(item), json.dumps(item, sort_keys=True)))
    if [score(item) for item in found] != [score(item) for item in value]:
        return value  # Not ordered by score: a difference to report.
    last = score(found[-1])
    return [{"score": i["score"]} if score(i) == last else i for i in found]


# -- differences on purpose, see docs/compatibility.md --


def accepted(request: str, status: int, body: Json) -> Json:
    """The body without what is allowed to differ."""
    body = ranked(without(body, VOLATILE))
    if status == 422 and "error" in body:
        body["error"]["message"] = "(validation messages have a new wording)"
    if "context-pack" in request or "build_context_pack" in request:
        body = without(body, VOLATILE_IN_PACKS)
    if body and isinstance(body, dict) and body.get("content") == []:
        # An empty list had no text at all.
        body["content"] = [{"type": "text", "text": []}]
    if "/admin/health" in request:
        body = {"status": body.get("status")}
    return body


# -- parameters --


class Known:
    """Values for parameters, taken from the old server."""

    def __init__(self) -> None:
        self.repositories: list[dict[str, Any]] = []

    @classmethod
    async def ask(cls, server: httpx.AsyncClient, limit: int) -> "Known":
        async def get(path: str) -> Json:
            response = await server.get(f"/api/v1{path}")
            response.raise_for_status()
            return response.json()

        known = cls()
        page: int | None = 1
        while page and len(known.repositories) < limit:
            found = await get(f"/repos?page_size=100&page={page}")
            known.repositories += found["items"]
            page = found["next_page"]
        del known.repositories[limit:]
        for repository in known.repositories:
            root = f"/repos/{repository['id']}"
            repository["docs"] = (await get(f"{root}/docs"))["items"]
            repository["files"] = (await get(f"{root}/files"))["items"]
            repository["issues"] = (await get(f"{root}/issues"))["items"]
            repository["pulls"] = (await get(f"{root}/pull-requests"))["items"]
            symbols = await server.get(f"/api/v1{root}/symbols")
            repository["symbols"] = symbols.json() if symbols.is_success else []
        return known

    def organizations(self) -> list[str]:
        owners = {r["full_name"].split("/")[0]: None for r in self.repositories}
        return [*owners, "unknown-organization"]

    def scopes(self) -> Iterator[Parameters]:
        """What the parameters that name a repository or an organization can be."""
        for r in self.repositories:
            yield {
                "repo_id": [r["id"]],
                "full_name": [r["full_name"]],
                "doc_id": [d["id"] for d in r["docs"][:6]] + [UNKNOWN_ID],
                "file_id": [*unique(s["file_id"] for s in r["symbols"])[:25], UNKNOWN_ID],
                "path": [f["path"] for f in r["files"][:25]] + ["unknown.py"],
                "symbol_name": [*unique(s["symbol_name"] for s in r["symbols"])[:5], "unknown"],
                "name": unique(s["symbol_name"] for s in r["symbols"])[:2],
                "number": [i["number"] for i in r["issues"][:3] + r["pulls"][:3]] + [999_999],
                "label": ["bug", "Área"],
                "author": ["alice", "unknown"],
            }
        yield {
            "repo_id": [UNKNOWN_ID],
            "full_name": ["no/such"],
            "doc_id": [UNKNOWN_ID],
            "file_id": [UNKNOWN_ID],
            "path": ["README.md"],
            "symbol_name": ["run"],
            "number": [1],
        }

    def common(self) -> Parameters:
        ids = [r["id"] for r in self.repositories[:5]]
        names = [r["full_name"] for r in self.repositories[:5]]
        parts = [name.split("/")[1][:4] for name in names[:3]]
        return {
            "organization": self.organizations(),
            "repository_ids": [ids, [*ids[:1], UNKNOWN_ID]],
            "full_names": [names, [*names[:1], "no/such"]],
            "query": QUERIES + parts,
            "question": QUERIES[:1],
            "task": QUERIES[:1],
            "state": ["open", "closed", "merged"],
            "kind": ["docs", "code", "issues", "prs", "note", "decision", "nonsense"],
            "limit": [1, 100, 0, 101],
            "page": [2, 0],
            "page_size": [1, 101],
            "threshold_days": [0, 90],
            "enabled_only": [True, False],
        }


def unique(values: Iterator[Any]) -> list[Any]:
    return [value for value in dict.fromkeys(values) if value]


def calls(required: list[str], optional: list[str], known: Known) -> Iterator[Parameters]:
    """Every value of the required parameters, and then each optional one."""
    common = known.common()
    is_scoped = "repo_id" in required or "full_name" in required
    for scope in known.scopes() if is_scoped else [{}]:
        values = common | scope
        if any(name not in values for name in required):
            continue
        first = {name: values[name][0] for name in required}
        yield first
        for name in [*required, *optional]:
            for value in values.get(name, []):
                if first.get(name) != value:
                    yield first | {name: value}


# -- reporting --


class Report:
    def __init__(self) -> None:
        self.compared = 0
        self.refused = 0
        self.different: dict[str, list[str]] = {}

    def add(self, request: str, old: Json, new: Json) -> None:
        self.compared += 1
        self.refused += is_refusal(old)
        if found := sorted(differences(old, new)):
            self.different[request] = found

    def print(self, limit: int) -> None:
        for request, found in list(self.different.items())[:limit]:
            print(request)
            for line in found[:6]:
                print(f"    {line}")
            if len(found) > 6:
                print(f"    and {len(found) - 6} more")
        counts = f"{self.compared} requests compared ({self.refused} refused by the old server)"
        print(f"{counts}, {len(self.different)} different")


def is_refusal(answer: Json) -> bool:
    structured = answer.get("structuredContent") or {}
    return (
        answer.get("status", 200) >= 400 or answer.get("isError") is True or "error" in structured
    )


async def all_of(checks: list[Callable[[], Awaitable[None]]]) -> None:
    """Four at a time, to stay clear of the limits of the servers."""
    slots = asyncio.Semaphore(4)

    async def run(check: Callable[[], Awaitable[None]]) -> None:
        async with slots:
            await check()

    await asyncio.gather(*map(run, checks))


# -- REST -----------------------------------------------------------------------------------------

# Operations with POST that only read.
READING = re.compile(r"/(search|ask|context-pack|code-search|feature-document|compare)$")


def rest_requests(known: Known) -> Iterator[tuple[str, str, Parameters, Parameters | None]]:
    """Method, path, query and body of every request."""
    contract = json.loads((CONTRACTS / "openapi.json").read_text())
    schemas = contract["components"]["schemas"]
    for path, item in contract["paths"].items():
        for method, operation in item.items():
            if method != "get" and not (method == "post" and READING.search(path)):
                continue
            if "/github/app/" in path:
                continue  # Starts a sign-in with a random state.
            parameters = operation.get("parameters", [])
            fields = body_fields(operation, schemas)
            required = [p["name"] for p in parameters if p["required"]]
            optional = [p["name"] for p in parameters if not p["required"]]
            required += [name for name, is_required in fields.items() if is_required]
            optional += [name for name, is_required in fields.items() if not is_required]
            for values in calls(required, optional, known):
                target = re.sub(
                    r"\{(\w+)\}", lambda name, values=values: str(values[name[1]]), path
                )
                in_query = {p["name"] for p in parameters if p["in"] == "query"}
                query = {k: v for k, v in values.items() if k in in_query}
                body = {k: v for k, v in values.items() if k in fields} if fields else None
                yield method, target, query, body
    yield "get", "/api/v1/repos/not-an-id/summary", {}, None


def body_fields(operation: Json, schemas: Json) -> dict[str, bool]:
    content = operation.get("requestBody", {}).get("content", {})
    reference = content.get("application/json", {}).get("schema", {}).get("$ref")
    if not reference:
        return {}
    schema = schemas[reference.rsplit("/", 1)[1]]
    return {name: name in schema.get("required", []) for name in schema["properties"]}


async def compare_rest(servers: list[httpx.AsyncClient], known: Known, report: Report) -> None:
    def check(
        method: str, path: str, query: Parameters, body: Parameters | None
    ) -> Callable[[], Awaitable[None]]:
        async def run() -> None:
            name = f"{method.upper()} {httpx.URL(path, params=query)} {body or ''}".strip()
            answers = []
            for server in servers:
                response = await server.request(method, path, params=query, json=body)
                kind = response.headers.get("content-type", "").partition(";")[0]
                value = response.json() if kind == "application/json" else response.text
                answers.append(
                    {
                        "status": response.status_code,
                        "type": kind,
                        "body": accepted(name, response.status_code, value),
                    }
                )
            report.add(name, *answers)

        return run

    await all_of([check(*request) for request in rest_requests(known)])


# -- MCP ------------------------------------------------------------------------------------------

WRITING = {"mnemosyne_remember", "mnemosyne_forget"}


async def compare_mcp(clients: list[Client], known: Known, report: Report) -> None:
    # The definitions are compared with the snapshot in the tests of the server.
    listed = [{tool.name: tool for tool in await client.list_tools()} for client in clients]
    report.add("tools/list", *({"names": sorted(tools)} for tools in listed))
    for client in clients:
        await client.call_tool_mcp("mnemosyne_list_organizations", {})  # Loads the signing keys.

    def check(name: str, arguments: Parameters) -> Callable[[], Awaitable[None]]:
        async def run() -> None:
            request = f"{name} {json.dumps(arguments, ensure_ascii=False)}"
            answers = []
            for client in clients:
                result = await client.call_tool_mcp(name, arguments)
                value = result.model_dump(mode="json", exclude_none=True)
                for content in value["content"]:
                    content["text"] = parsed(content.get("text"))
                answers.append(accepted(request, 200, value))
            report.add(request, *answers)

        return run

    checks = []
    for name, tool in listed[0].items():
        if name in WRITING:
            continue
        schema = tool.inputSchema
        required = schema.get("required", [])
        optional = [p for p in schema.get("properties", {}) if p not in required]
        checks += [check(name, arguments) for arguments in calls(required, optional, known)]
    await all_of(checks)


def parsed(text: str | None) -> Json:
    try:
        return json.loads(text or "")
    except ValueError:
        return text


# -- command --


async def compare(rest: list[str], mcp: list[str], token: str, repositories: int) -> Report:
    report = Report()
    headers = {"Authorization": f"Bearer {token}"}
    servers = [httpx.AsyncClient(base_url=url, headers=headers, timeout=60) for url in rest]
    for server in servers:
        # The Python release refuses tokens that arrive while it loads the first signing keys.
        (await server.get("/api/v1/repos")).raise_for_status()
    known = await Known.ask(servers[0], repositories)
    await compare_rest(servers, known, report)
    for server in servers:
        await server.aclose()
    if mcp:
        old, new = (Client(f"{url}/mcp", auth=BearerAuth(token)) for url in mcp)
        async with old, new:
            await compare_mcp([old, new], known, report)
    return report


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.partition("\n")[0])
    parser.add_argument("--rest", nargs=2, required=True, metavar=("OLD", "NEW"))
    parser.add_argument("--mcp", nargs=2, default=[], metavar=("OLD", "NEW"))
    parser.add_argument("--repositories", type=int, default=25, help="how many to compare")
    parser.add_argument("--show", type=int, default=40, help="how many differences to print")
    options = parser.parse_args()
    token = os.environ["COMPARE_TOKEN"]
    report = asyncio.run(compare(options.rest, options.mcp, token, options.repositories))
    report.print(options.show)
    sys.exit(1 if report.different else 0)


if __name__ == "__main__":
    main()
