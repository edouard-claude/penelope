"""Transfert GUI des secrets référencés et, sur demande, du coffre personnel."""

import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path


def grant(raw, *, durable=False):
    data = json.loads(raw)
    tokens = data["tokens"]
    if tokens.get("expires_at_ms") != 2**63 - 1:
        if not tokens.get("refresh_token"):
            # Une date de fin ne suffit pas à distinguer un accès temporaire
            # d’un consentement durable explicitement vérifié au transfert.
            if (
                durable
                and tokens.get("access_token")
                and tokens.get("expires_at_ms", 0) > time.time() * 1000
            ):
                return raw
            return None
        tokens.update(access_token="", expires_at_ms=1)
    return json.dumps(data)


def required(source):
    names = set(json.loads((source / "secret-names.json").read_text()))
    for file in sorted((source / "mcp.d").glob("*.toml")):
        if file.is_symlink():
            raise ValueError("Définition redirigée")
        refs = set(re.findall(r"\$\{SECRET:([\w.-]+)\}", file.read_text()))
        key = "mcp." + file.stem + ".oauth"
        if key in names:
            refs.add(key)
        if not refs <= names:
            raise ValueError("Référence absente du trousseau")
        yield from sorted(refs)


def main():
    base = Path.home() / ".local/penelope-v2"
    sys.path.insert(0, str(base))
    import service
    import telegram

    os.environ["PENELOPE_HOME"] = str(service.R)
    from surface import rpc

    service.guard()
    if (
        not telegram.exclusive()
        or "fichier chiffré" not in rpc("secret.backend")["backend"]
    ):
        raise RuntimeError("Transfert non autorisé")
    have = set(rpc("secret.list"))
    durable = set(sys.argv[1:])
    stats = {}
    keys = set(required(service.V))
    if "--personal" in durable:
        names = json.loads((service.V / "secret-names.json").read_text())
        keys.update(k for k in names if k.startswith(("ci.", "secret-")))
    for key in sorted(keys):
        if key in have:
            stats[key] = "présent"
            continue
        try:
            result = subprocess.run(
                [
                    "/usr/bin/security",
                    "find-generic-password",
                    "-a",
                    "penelope",
                    "-s",
                    "penelope." + key,
                    "-w",
                ],
                capture_output=True,
                timeout=15,
                check=True,
            )
            value = result.stdout.decode().rstrip("\n")
            if key.endswith(".oauth"):
                value = grant(value, durable=key in durable)
            if not value:
                stats[key] = "réautoriser"
            elif rpc("secret.set", name=key, value=value)["stored"]:
                stats[key] = "chiffré"
        except (
            OSError,
            KeyError,
            ValueError,
            RuntimeError,
            subprocess.SubprocessError,
        ) as error:
            stats[key] = type(error).__name__
    return stats


if __name__ == "__main__":
    os.umask(0o077)
    try:
        report = main()
    except (
        OSError,
        KeyError,
        ValueError,
        RuntimeError,
        subprocess.SubprocessError,
    ) as error:
        report = {"error": type(error).__name__}
    if "--personal" in sys.argv:
        from collections import Counter

        report = dict(Counter(report.values()))
    Path(__file__).with_suffix(".result").write_text(json.dumps(report))
