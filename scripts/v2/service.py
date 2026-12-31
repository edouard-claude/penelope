#!/opt/homebrew/bin/python3.14
"""Services macOS du profil local. Relance optionnelle après transfert de Telegram."""

import hashlib
import json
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
manifest = B / "activated.json"
active = manifest.is_file()
rights = B / "parity.json"


def exclusions():
    restricted = "git_push,workflow_start,workflow_control,read_terminal"
    if not active or not rights.exists():
        return "shell_exec,config_set,git_clone," + restricted
    if (
        rights.resolve() != rights
        or rights.stat().st_mode & 0o077
        or json.loads(rights.read_text()).get("profile")
        not in ("workspace-write", "full")
    ):
        raise RuntimeError("Reprise des permissions non vérifiée")
    report = json.loads(rights.read_text())
    sb = tomllib.loads((R / "config/config.toml").read_text())["sandbox"]
    if (
        sb.get("default_profile") != report["profile"]
        or sb.get("shell_network") is not False
    ):
        raise RuntimeError("Confinement du shell requis")
    if report["profile"] == "full":
        with BIN.open("rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != report.get(
                "network_guard"
            ):
                raise RuntimeError("Binaire de contrôle réseau non vérifié")
    return restricted


def shell_environment():
    if (
        not active
        or not rights.exists()
        or json.loads(rights.read_text())["profile"] != "full"
    ):
        return {}
    # La session du Mac est réservée au shell. Seules les sondes de
    # disponibilité du daemon utilisent également le chemin de la CLI.
    private = [
        V,
        Path(str(V) + "Sync"),
        B / "master",
        B / "backups",
        B / "telegram",
        B / "logs",
        B / "tmp/parity07",
        B / "bin",
        B / "service.py",
        B / "whatsapp.sparsebundle",
        rights,
        R / "config",
        R / "state",
        R / "data/mcp-data",
        R / "data/mcp.d",
        R / "data/hooks.d",
        R / "data/secrets.enc",
        R / "data/penelope.db",
        R / "data/penelope.db-wal",
        R / "data/penelope.db-shm",
    ]
    if any(os.pathsep in str(p) for p in private):
        raise RuntimeError("Chemin ambigu")
    return {
        "PENELOPE_SHELL_HOME": str(H),
        "PENELOPE_SHELL_PROTECT": os.pathsep.join(map(str, private)),
        "GH_CONFIG_DIR": str(H / ".config/gh"),
    }


bot = (B / "telegram/enabled").is_file()
jobs = (
    ["mlx", "audio", "telegram", "daemon", "surface"]
    if bot
    else ["daemon", "surface", "mlx", "audio"]
)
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
ports = {
    "telegram": 18285,
    "mlx": 18282,
    "audio": 18283,
    "surface": 18284,
    "daemon": 18277,
}


def denied():
    return [
        "~/.ssh",
        "~/.aws",
        "~/.gnupg",
        "~/.config/gh",
        "~/.netrc",
        "~/.kube",
        "~/.docker/config.json",
        "{data}/penelope.db",
        "{data}/secrets.enc",
        "{data}/mcp.d",
        "{data}/hooks.d",
        "{config}",
        "{state}",
        str(V),
        str(V) + "Sync",
        str(B / "master"),
        str(B / "backups"),
        str(B / "telegram"),
        str(B / "logs"),
        str(H / ".ssh"),
        str(H / ".aws"),
        str(H / ".config/gh"),
        str(H / ".gnupg"),
        str(H / ".netrc"),
        str(H / ".kube"),
        str(H / ".docker/config.json"),
    ]


def inference_allowed(cfg):
    hybrid = cfg["models"]["routing"]["hybrid"]
    cloud = cfg["providers"]["openrouter"]
    if hybrid["mode"] in ("local_only", "offline"):
        return not cloud["enabled"]
    return (
        active
        and hybrid["mode"] == "balanced"
        and cloud["enabled"] is True
        and cloud.get("base_url", "https://openrouter.ai/api/v1").rstrip("/")
        == "https://openrouter.ai/api/v1"
        and hybrid.get("cloud", "").startswith("openrouter:")
        and hybrid.get("max_usd_per_million", 0) > 0
        and bool(hybrid.get("export_projects"))
        and not cfg["providers"].get("codex", {}).get("enabled", False)
    )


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
    # Les dossiers vides ne figurent pas dans les sauvegardes par fichier.
    mcp = R / "data/mcp.d"
    if mcp.resolve() != mcp or mcp.is_symlink():
        raise RuntimeError("Répertoire MCP redirigé")
    mcp.mkdir(mode=0o700, exist_ok=True)
    if active:
        if not bot or manifest.is_symlink() or manifest.stat().st_mode & 0o077:
            raise RuntimeError("Transfert incomplet")
        if any(f.is_symlink() or not f.is_file() for f in mcp.iterdir()):
            raise RuntimeError("Définition MCP redirigée")
        actual = {
            f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in mcp.iterdir()
        }
        if actual != json.loads(manifest.read_text()):
            raise RuntimeError("Définitions MCP modifiées")
    cfg = tomllib.loads((R / "config/config.toml").read_text())
    if (
        not inference_allowed(cfg)
        or cfg["webhooks"]["listen"]
        or cfg["providers"]["local"]["base_url"] != "http://127.0.0.1:18282/v1"
        or cfg["providers"]["extra"]["audio"]["base_url"] != "http://127.0.0.1:18283/v1"
        or cfg["mcp"]["callback_port"] != 18277
        or (not active and any(mcp.iterdir()))
        or (
            active
            and (
                not set(denied()).issubset(cfg["sandbox"]["deny_read"])
                or cfg["sandbox"]["allow_full_for"] != ["safaridriver"]
                or cfg["sandbox"]["allow_keychain_for"] != ["mailbridge"]
            )
        )
    ):
        raise RuntimeError("Profil non passif")
    if bot:
        import telegram

        if not telegram.exclusive() or (
            cfg["telegram"].get("token") != "${SECRET:telegram_local_v2}"
            or cfg["telegram"].get("api_base") != "http://127.0.0.1:18285"
        ):
            raise RuntimeError("Transfert Telegram non vérifié")
    elif cfg["telegram"].get("token"):
        raise RuntimeError("Canal sans transfert explicite")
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


LOGIN = "local.penelope.v2.login"
AGENT = H / "Library/LaunchAgents" / (LOGIN + ".plist")


def login_agent(enable):
    if AGENT.is_symlink() or AGENT.parent.resolve() != AGENT.parent:
        raise RuntimeError("LaunchAgent redirigé")
    spec = {
        "Label": LOGIN,
        "ProgramArguments": [str(B / "service.py"), "login"],
        "RunAtLoad": True,
        "KeepAlive": {"SuccessfulExit": False},
        "ThrottleInterval": 60,
        "Umask": 63,
    }
    if AGENT.exists() and plistlib.loads(AGENT.read_bytes()) != spec:
        raise RuntimeError("LaunchAgent inconnu")
    if not enable:
        if AGENT.exists():
            AGENT.unlink()
            sp.run(
                ["launchctl", "bootout", DOMAIN + "/" + LOGIN],
                check=False,
                capture_output=True,
            )
        return
    if not bot:
        raise RuntimeError("Transfert Telegram requis")
    guard()
    if not AGENT.exists():
        with AGENT.open("xb") as f:
            plistlib.dump(spec, f)


def stop(job):
    sp.run(
        ["launchctl", "bootout", DOMAIN + "/" + label(job)],
        check=False,
        capture_output=True,
    )
    for _ in range(300):
        if not live(job) and not running(job):
            return
        time.sleep(0.1)
    raise RuntimeError(f"Arrêt non confirmé ({job})")


def start(job):
    guard()
    if job == "daemon" and active:
        private = R / "data/mcp.d/whatsapp.toml"
        if private.exists():
            connector = tomllib.loads(private.read_text())
            if connector.get("enabled", True):
                from volume import MOUNT, ROOT, attach

                cfg = tomllib.loads((R / "config/config.toml").read_text())
                if (
                    connector["env"]["WA_DATA_DIR"] != str(MOUNT)
                    or str(ROOT) not in cfg["sandbox"]["deny_read"]
                ):
                    raise RuntimeError("Stockage WhatsApp non isolé")
                attach()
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
        if job == "daemon" and bot:
            profile += '(allow network-outbound (remote ip "localhost:18285"))'
        if job == "surface":
            profile += f'(allow file-write* (literal "{R.with_suffix(".surface")}"))'
        path = B / (job + ".sb")
        path.write_text(profile)
        values = env.copy()
        if active and job == "mlx":
            values["PENELOPE_MLX_TOOLS"] = "1"
        if active and job == "daemon":
            values["PATH"] += f":{H}/.local/bin:{H}/go/bin:{H}/.cargo/bin"
            values["PENELOPE_DISABLED_TOOLS"] = exclusions()
            values.update(shell_environment())
            values["npm_config_offline"] = "true"
        if job == "telegram":
            # Le trousseau de la session GUI doit rester accessible au seul pont.
            values = {}
            cmd = [sys.executable, "-IB", B / "telegram.py"]
        elif job == "daemon":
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
                        map(
                            str,
                            cmd
                            # Seatbelt refuse le cumul avec les profils MCP natifs.
                            if job == "telegram" or (active and job == "daemon")
                            else ["/usr/bin/sandbox-exec", "-f", path, *cmd],
                        )
                    ),
                    "WorkingDirectory": str(
                        B / "models" if job in ("mlx", "audio") else B / "home"
                    ),
                    "StandardOutPath": log,
                    "StandardErrorPath": log,
                    "RunAtLoad": True,
                    "KeepAlive": bot,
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
    if op == "model":
        from qwen import control

        guard()
        if (
            active
            and targets == ["small"]
            and tomllib.loads((R / "config/config.toml").read_text())["providers"][
                "local"
            ]["context_window"]
            > 40960
        ):
            raise RuntimeError("Réduire le contexte à 40960 avant de changer de modèle")
        control(B, R, targets)
        sys.exit(0)
    if op == "login":
        if not bot or not AGENT.is_file():
            sys.exit(0)
        op = "start"
    if op in ("enable-login", "disable-login", "disable"):
        login_agent(op == "enable-login")
        if op != "disable":
            sys.exit(0)
    targets = targets or jobs
    if not set(targets) <= set(jobs):
        raise SystemExit(" ".join(jobs))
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
        raise SystemExit(
            "start stop status logs doctor model restart disable enable-login disable-login"
        )
    print(R)
    for j in targets:
        print(j, live(j), "prêt" if running(j) else "arrêté")
