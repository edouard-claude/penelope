"""Installe un seul agent du compte courant, sans secret dans les plists."""
import os
import pathlib
import plistlib
import subprocess
import sys

os.umask(0o077)
home = pathlib.Path.home()
base = home / "Library/Application Support/PenelopeSync"
agents = home / "Library/LaunchAgents"
agents.mkdir(exist_ok=True)
mode = sys.argv[1]
if mode == "worker":
    args = [str(base / "mac.sh"), "worker", "mac"]
elif mode == "runtime":
    args = ["/usr/bin/python3", "-I", str(base / "runtime.py")]
elif mode == "daemon":
    args = [str(base / "penelope"), "daemon"]
elif mode == "renew":
    args = ["/opt/homebrew/bin/python3", "-I", str(base / "renew.py")]
elif mode == "audio":
    args = [str(base / "audio/bin/mlx_audio.server"), "--host", "127.0.0.1",
            "--port", "18183", "--allowed-origins", "http://127.0.0.1:18183"]
elif mode == "mlx":
    # Le chat et la revue de mémoire produisent chacun des segments système,
    # utilisateur et assistant. Avec deux entrées, la revue évince le fil actif.
    args = [str(base / "mlx/bin/mlx_lm.server"), "--host", "127.0.0.1",
            "--port", "18182", "--model", sys.argv[2], "--log-level", "ERROR",
            "--chat-template-args", '{"enable_thinking":false}',
            "--prompt-cache-size", "6", "--prompt-cache-bytes", "3GB"]
else:
    raise SystemExit("agent inconnu")
label = "app.penelope.sync." + mode
dest = agents / (label + ".plist")
with dest.open("xb") as f:
    plistlib.dump(dict(Label=label, ProgramArguments=args, RunAtLoad=True,
                       # Le worker finit sa prise avant de quitter : 30 min au plus
                       # (LIMIT, activity.rs), et 30 s pour publier le résultat.
                       **({"ExitTimeOut": 1830} if mode == "worker" else {}),
                       **({"StartInterval": 43200, "StartCalendarInterval": {"Hour": 10, "Minute": 15}} if mode == "renew" else {"KeepAlive": True}), ThrottleInterval=10, WorkingDirectory=str(base),
                       EnvironmentVariables={"HF_HUB_OFFLINE":"1","HOME":str(home)},
                       StandardErrorPath=str(base/(mode+".log"))),f)
subprocess.run(["launchctl", "bootstrap", "gui/"+str(os.getuid()), str(dest)],check=True)
