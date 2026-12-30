"""Sélection hors ligne sur trois modèles factices."""

from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import qwen


def blocked(fn):
    try:
        fn()
    except (ValueError, RuntimeError):
        return
    raise AssertionError("Sélection acceptée à tort")


def test(root):
    (root / qwen.MODELS["heretic"]).mkdir()
    blocked(lambda: qwen.selected(root))
    (root / qwen.MODELS["small"]).mkdir()
    assert qwen.selected(root) == "small"
    blocked(lambda: qwen.write(root, "standard"))
    blocked(lambda: qwen.write(root, "../outside"))
    (root / qwen.MODELS["standard"]).mkdir()
    assert qwen.selected(root) == "standard"
    server = ["standard"]

    def restart():
        server.append(qwen.selected(root))

    def request(path, body=None):
        if path == "models":
            return {"data": [{"id": str(root / qwen.MODELS[server[-1]])}]}
        assert body["model"] == "default_model"
        return {
            "choices": [
                {"message": {"content": "OK" if server[-1] == "heretic" else ""}}
            ]
        }

    with patch.object(qwen, "request", request):
        blocked(lambda: qwen.switch(root, "heretic", restart, lambda: False))
        assert server == ["standard"]
        qwen.switch(root, "heretic", restart, lambda: True)
        assert qwen.selected(root) == qwen.active(root) == "heretic"
        blocked(lambda: qwen.switch(root, "small", restart, lambda: True))
        assert server == ["standard", "heretic", "small", "heretic"]
        assert qwen.selected(root) == qwen.active(root) == "heretic"
        (root / qwen.MODELS["heretic"]).rmdir()
        blocked(lambda: qwen.selected(root))
    print("OK sélection, modèle absent, tour en cours et retour après réponse vide")


if __name__ == "__main__":
    with TemporaryDirectory() as d:
        test(Path(d).resolve())
