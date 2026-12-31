"""Contrôle de lecture des CLI dans la session graphique et le profil du shell."""

import contextlib
import json
import os
import plistlib
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path


def user(cli, env, *args):
    try:
        r = subprocess.run(
            [cli, "api", *args, "user"],
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            check=False,
            timeout=16,
        )
        return r.returncode == 0 and bool(json.loads(r.stdout)["id"])
    except (ValueError, TypeError, KeyError, OSError, subprocess.TimeoutExpired):
        return False


@contextlib.contextmanager
def route(env, config):
    """Même trajet que la compétence du propriétaire. TLS de bout en bout."""
    if not config:
        yield env, []
        return
    import ipaddress
    import re

    host = config["host"]
    ip = ipaddress.ip_address(config["node"])
    if not re.fullmatch(r"[a-z0-9][a-z0-9.-]+", host) or ip not in ipaddress.ip_network(
        "100.64.0.0/10"
    ):
        raise ValueError("Destination privée incorrecte")

    class Connect(socketserver.StreamRequestHandler):
        def handle(self):
            self.request.settimeout(18)
            if not self.rfile.readline(2048).startswith(
                f"CONNECT {host}:443 ".encode()
            ):
                return
            for _ in range(50):
                if self.rfile.readline(4096) == b"\r\n":
                    break
            else:
                return
            with subprocess.Popen(
                [
                    "/opt/homebrew/bin/tailscale",
                    "--socket=" + config["socket"],
                    "nc",
                    str(ip),
                    "443",
                ],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
            ) as proc:

                def forward():
                    with contextlib.suppress(OSError, ValueError):
                        while block := self.request.recv(65536):
                            proc.stdin.write(block)
                            proc.stdin.flush()
                        proc.stdin.close()

                try:
                    self.request.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    threading.Thread(target=forward, daemon=True).start()
                    while block := os.read(proc.stdout.fileno(), 65536):
                        self.request.sendall(block)
                finally:
                    proc.terminate()

    with socketserver.TCPServer(("127.0.0.1", 0), Connect) as proxy:
        proxy.timeout = 20
        threading.Thread(target=proxy.handle_request, daemon=True).start()
        yield (
            dict(
                env,
                HTTPS_PROXY="http://127.0.0.1:" + str(proxy.server_address[1]),
                NO_PROXY="",
                no_proxy="",
            ),
            ["--hostname", host],
        )


def worker():
    names, config = json.loads(sys.argv[1])
    env = dict(
        os.environ,
        GH_NO_UPDATE_NOTIFIER="1",
        GH_PROMPT_DISABLED="1",
        GLAB_CHECK_UPDATE="false",
    )
    status = {}
    if "gh" in names:
        status["gh"] = user("/opt/homebrew/bin/gh", env)
    if "glab" in names:
        with route(env, config) as (network, options):
            status["glab"] = user("/opt/homebrew/bin/glab", network, *options)
    print(json.dumps(status))


def check(service, names):
    # SSH ne voit pas le même trousseau que le LaunchAgent. Le processus
    # temporaire ne reçoit ni clé du daemon ni donnée d'utilisateur.
    if not names:
        return []
    base = service.B
    cfg = plistlib.loads((base / "daemon.plist").read_bytes())["EnvironmentVariables"]
    if not cfg.get("PENELOPE_SHELL_HOME"):
        return names
    path = base / "telegram/cli-route.json"
    config = json.loads(path.read_text()) if path.is_file() else None
    env = {k: cfg[k] for k in ("HOME", "LANG", "TMPDIR", "PATH", "GH_CONFIG_DIR")}
    profile = "(version 1)(allow default)" + "".join(
        "(deny file-read* file-write* (subpath "
        + json.dumps(p, ensure_ascii=False)
        + "))"
        for p in cfg["PENELOPE_SHELL_PROTECT"].split(os.pathsep)
    )
    with tempfile.TemporaryDirectory(dir=base / "backups") as temp:
        root = Path(temp)
        out = root / "status"
        label = "local.penelope.v2.audit." + root.name
        spec = {
            "Label": label,
            "ProgramArguments": [
                "/usr/bin/sandbox-exec",
                "-p",
                profile,
                "/usr/bin/env",
                "HOME=" + cfg["PENELOPE_SHELL_HOME"],
                "/opt/homebrew/bin/python3.14",
                "-IB",
                str(base / "cli_probe.py"),
                json.dumps([names, config]),
            ],
            "EnvironmentVariables": env,
            "WorkingDirectory": str(service.R / "data/workspace"),
            "StandardOutPath": str(out),
            "RunAtLoad": True,
            "Umask": 63,
        }
        job = root / "check.plist"
        job.write_bytes(plistlib.dumps(spec))
        subprocess.run(["launchctl", "bootstrap", service.DOMAIN, job], check=True)
        try:
            for _ in range(90):
                if out.exists() and out.read_bytes().endswith(b"\n"):
                    result = json.loads(out.read_text())
                    return [k for k in names if result.get(k) is not True]
                time.sleep(0.5)
            return names
        finally:
            subprocess.run(
                ["launchctl", "bootout", service.DOMAIN + "/" + label], check=False
            )


if __name__ == "__main__":
    worker()
