"""Essai local sans trousseau, identifiant réel ou requête externe."""

import hashlib
import http.client
import json
import secrets
import tempfile
import threading
from pathlib import Path
from unittest.mock import patch

import telegram as tg


def test_gateway():
    key = secrets.token_hex(32)
    signature = hashlib.sha256(key.encode()).hexdigest()
    assert tg.route("/bot" + key + "/setWebhook", signature, "POST") is None
    assert tg.route("/file/bot" + key + "/../getMe", signature, "GET") is None
    with (
        tempfile.TemporaryDirectory() as d,
        tg.Server(("127.0.0.1", 0), tg.Handler) as server,
        patch.object(tg, "DIR", Path(d)),
        patch.object(tg, "exclusive", return_value=False) as exclusive,
        patch.object(
            tg,
            "call",
            return_value=(200, b'{"ok":true,"result":[]}', "application/json"),
        ) as call,
    ):
        server.credential = "fixture"
        server.signature = signature
        server.floor = 30
        threading.Thread(target=server.serve_forever, daemon=True).start()

        def get(offset, token=key):
            c = http.client.HTTPConnection(*server.server_address, timeout=3)
            try:
                c.request(
                    "POST",
                    "/bot" + token + "/getUpdates",
                    json.dumps({"offset": offset}),
                    {"Host": "127.0.0.1:18285"},
                )
                return c.getresponse().status
            finally:
                c.close()

        try:
            assert get(30) == 403
            (Path(d) / "enabled").touch()
            assert get(30) == 409
            exclusive.return_value = True
            assert get(30, secrets.token_hex(32)) == 403
            assert get(29) == 409
            assert get(30) == 200
            assert call.call_count == 1
        finally:
            server.shutdown()


if __name__ == "__main__":
    test_gateway()
    print("Contrôle d’accès, exclusivité et curseur OK")
