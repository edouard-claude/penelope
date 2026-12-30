#!/opt/homebrew/bin/python3.14
"""Services locaux éphémères du profil passif macOS. Aucun LaunchAgent à la connexion."""

import os
import plistlib
import shutil
import socket
import subprocess as sp
import sys
import time
import tomllib
from pathlib import Path

os.umask(0o077)
H = Path.home()
B = H / ".local/penelope-v2"
R = H / ".penelope-v2-local"
V = H / "Library/Application Support/Penelope"
BIN = B / "bin/penelope-v2"
DOMAIN = f"gui/{os.getuid()}"
jobs = ["daemon", "surface", "mlx", "audio"]
env = {
    "HOME": str(B / "home"),
    "TMPDIR": str(B / "tmp"),
    "PATH": "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin",
    "LANG": "fr_FR.UTF-8",
    "HF_HUB_OFFLINE": "1",
    "TRANSFORMERS_OFFLINE": "1",
    "HF_HUB_DISABLE_TELEMETRY": "1",
    "PYTHONDONTWRITEBYTECODE": "1",
    "PENELOPE_SECRETS": "file",
    "PENELOPE_MASTER_KEY_FILE": str(B / "master"),
}
ports = {"mlx": 18282, "audio": 18283, "surface": 18284, "daemon": 18277}


def guard():
    if (
        R.resolve() != R
        or (R / ".penelope-v2").read_bytes() != b"2\n"
        or B.resolve() != B
    ):
        raise RuntimeError("Profil V2 absent ou redirigé")
    if not (R / "state/rpc.sock").exists():
        from migrate import validate

        if not R.with_suffix(".surface").is_socket():
            validate(R)
    for d in [R, B]:
        if d.stat().st_uid != os.getuid() or d.stat().st_mode & 0o077:
            raise RuntimeError("Dossier non privé")
    cfg = tomllib.loads((R / "config/config.toml").read_text())
    if (
        cfg["models"]["routing"]["hybrid"]["mode"] != "local_only"
        or cfg["providers"]["openrouter"]["enabled"]
        or cfg["webhooks"]["listen"]
        or cfg["providers"]["local"]["base_url"] != "http://127.0.0.1:18282/v1"
        or cfg["providers"]["extra"]["audio"]["base_url"] != "http://127.0.0.1:18283/v1"
        or cfg["mcp"]["callback_port"] != 18277
        or any((R / "data/mcp.d").iterdir())
    ):
        raise RuntimeError("Profil non passif")
    if shutil.disk_usage(R).free < 41 * 2**30:
        raise RuntimeError("Réserve disque")


def label(job):
    return "local.penelope.v2." + job


def live(job):
    p = sp.run(
        ["launchctl", "print", DOMAIN + "/" + label(job)],
        check=False,
        capture_output=True,
        text=True,
    )
    return next(
        (
            int(x.split("=")[1])
            for x in p.stdout.splitlines()
            if x.strip().startswith("pid = ")
        ),
        0,
    )


def running(job):
    with socket.socket(socket.AF_UNIX if job == "daemon" else socket.AF_INET) as s:
        s.settimeout(0.5)
        return (
            s.connect_ex(
                str(R / "state/rpc.sock")
                if job == "daemon"
                else ("127.0.0.1", ports[job])
            )
            == 0
        )


def stop(job):
    sp.run(
        ["launchctl", "bootout", DOMAIN + "/" + label(job)],
        check=False,
        capture_output=True,
    )
    for _ in range(100):
        if not live(job) and not running(job):
            return
        time.sleep(0.1)


def start(job):
    guard()
    if live(job) and running(job):
        return
    if running(job):
        raise RuntimeError(f"Port ou socket déjà occupé ({job})")
    if not live(job):
        sp.run(
            ["launchctl", "bootout", DOMAIN + "/" + label(job)],
            check=False,
            capture_output=True,
        )
        profile = '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))'
        profile += '(deny file-write* (subpath "' + str(H) + '"))'
        for path in [B / "home", B / "tmp", B / "logs", R]:
            profile += f'(allow file-write* (subpath "{path}"))'
        profile += f'(deny file-write* (subpath "{V}") (subpath "{V}Sync"))'
        if job in ["daemon", "surface"]:
            profile += f'(deny file-read* (subpath "{V}") (subpath "{V}Sync"))'
            profile += '(allow network-outbound (remote ip "localhost:18282") (remote ip "localhost:18283"))'
        if job == "surface":
            profile += f'(allow file-write* (literal "{R.with_suffix(".surface")}"))'
        path = B / (job + ".sb")
        path.write_text(profile)
        values = env.copy()
        if job == "daemon":
            values["PENELOPE_HOME"] = str(R)
            cmd = [BIN, "--home", R, "daemon"]
        elif job == "surface":
            values["PENELOPE_HOME"] = str(R)
            cmd = [sys.executable, "-B", B / "surface.py"]
        else:
            py = Path(str(V) + "Sync") / job / "bin/python"
            if not py.is_file():
                package = {"mlx": "mlx-lm", "audio": "mlx-audio"}[job]
                py = H / ".local/share/uv/tools" / package / "bin/python"
            if not py.is_file():
                raise RuntimeError(f"Environnement absent pour {job}")
            cmd = [py, "-B", B / "models.py", job]
        logfile = B / "logs" / (job + ".log")
        if logfile.is_symlink():
            raise RuntimeError("Journal redirigé")
        if logfile.exists() and logfile.stat().st_size > 8 * 1024 * 1024:
            logfile.rename(logfile.with_suffix(".previous"))
        logfile.touch(mode=0o600)
        logfile.chmod(0o600)
        log = str(logfile)
        f = B / (job + ".plist")
        f.write_bytes(
            plistlib.dumps(
                {
                    "Label": label(job),
                    "EnvironmentVariables": values,
                    "ProgramArguments": list(
                        map(str, ["/usr/bin/sandbox-exec", "-f", path, *cmd])
                    ),
                    "WorkingDirectory": str(
                        B / "models" if job in ("mlx", "audio") else B / "home"
                    ),
                    "StandardOutPath": log,
                    "StandardErrorPath": log,
                    "RunAtLoad": True,
                    "Umask": 63,
                }
            )
        )
        sp.run(["launchctl", "bootstrap", DOMAIN, f], check=True)
    for _ in range(450):
        if running(job) and live(job):
            return
        time.sleep(0.2)
        if not live(job):
            break
    raise RuntimeError(f"{job} indisponible, voir {B}/logs/{job}.log")


if __name__ == "__main__":
    op, *targets = sys.argv[1:] or ["status"]
    targets = targets or jobs
    if not set(targets) <= set(jobs):
        raise SystemExit("daemon surface mlx audio")
    if op in ("stop", "restart", "disable"):
        for j in reversed(targets):
            stop(j)
            if j == "surface" and R.with_suffix(".surface").is_socket() and not live(j):
                R.with_suffix(".surface").unlink()
    if op in ("start", "restart"):
        for j in targets:
            start(j)
    elif op == "doctor":
        guard()
        sp.run([BIN, "--home", R, "doctor"], env=env, check=True)
    elif op == "logs":
        os.execvp(
            "tail", ["tail", "-F", *[str(B / "logs" / (j + ".log")) for j in targets]]
        )
    elif op not in ("status", "stop", "disable"):
        raise SystemExit("start stop status logs doctor restart disable")
    print(R)
    for j in targets:
        print(j, live(j), "prêt" if running(j) else "arrêté")
