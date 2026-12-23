import ipaddress

import pytest

from app.infrastructure.security import url_guard


@pytest.fixture(autouse=True)
def _public_github_address(monkeypatch):
    """Some CI runners resolve api.github.com to a proxy on a loopback address."""
    resolve = url_guard._resolve

    def fake(host: str) -> list[url_guard.IPAddress]:
        if host == "api.github.com":
            return [ipaddress.ip_address("140.82.112.6")]
        return resolve(host)

    monkeypatch.setattr(url_guard, "_resolve", fake)
