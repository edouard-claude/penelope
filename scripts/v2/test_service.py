"""Politiques du lanceur sur le seul exemple distribué, sans commande système."""

import tomllib
from pathlib import Path
from unittest.mock import patch

import service


def test_inference():
    path = Path(__file__).with_name("configuration-exemple.toml")
    cfg = tomllib.loads(path.read_text())
    hybrid = cfg["models"]["routing"]["hybrid"]
    cloud = cfg["providers"]["openrouter"]
    assert hybrid["mode"] == "local_only" and service.inference_allowed(cfg)
    cloud["enabled"] = True
    for mode in ("local_only", "offline", "balanced"):
        hybrid["mode"] = mode
        assert not service.inference_allowed(cfg)
    hybrid.update(
        cloud="openrouter:test/model",
        export_projects=["personal"],
        max_usd_per_million=2,
    )
    with patch.object(service, "active", False):
        assert not service.inference_allowed(cfg)
    with patch.object(service, "active", True):
        assert service.inference_allowed(cfg)
        cloud["base_url"] = "https://example.invalid"
        assert not service.inference_allowed(cfg)
    print("OK profil local, hors ligne, coexistence passive, hybride et destination")


if __name__ == "__main__":
    test_inference()
