"""Installation explicite du collecteur autonome du profil V2 local sur macOS."""

import os
import plistlib
import subprocess
from pathlib import Path

HOME = Path.home()
HERE = HOME / ".local/penelope-v2-monitor"
LABEL = "local.penelope.v2.monitor"
DOMAIN = f"gui/{os.getuid()}"
AGENT = HOME / "Library/LaunchAgents" / (LABEL + ".plist")


def install():
    spec = {
        "Label": LABEL,
        "ProgramArguments": [
            "/opt/homebrew/bin/python3.14",
            "-IB",
            str(HERE / "monitor.py"),
            "sample",
        ],
        "RunAtLoad": True,
        "StartCalendarInterval": [{"Minute": i} for i in range(0, 60, 10)],
        "ProcessType": "Background",
        "LowPriorityIO": True,
        "Nice": 10,
        "Umask": 63,
    }
    if AGENT.is_symlink() or AGENT.parent.resolve() != AGENT.parent:
        raise ValueError("Agent redirigé")
    if AGENT.exists() and plistlib.loads(AGENT.read_bytes()) != spec:
        raise ValueError("Agent existant différent")
    source = Path(__file__).resolve().with_name("monitor.py")
    target = HERE / "monitor.py"
    # Ne jamais écraser une variante installée à la main.
    if target.is_symlink() or (
        target.exists() and target.read_bytes() != source.read_bytes()
    ):
        raise ValueError("Un autre collecteur est installé")
    if not target.exists():
        with target.open("xb") as out:
            out.write(source.read_bytes())
    if not AGENT.exists():
        with AGENT.open("xb") as out:
            plistlib.dump(spec, out)
    if subprocess.run(
        ["/bin/launchctl", "print", DOMAIN + "/" + LABEL],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=False,
    ).returncode:
        subprocess.run(["/bin/launchctl", "bootstrap", DOMAIN, AGENT], check=True)


if __name__ == "__main__":
    os.umask(0o077)
    HERE.mkdir(mode=0o700, parents=True, exist_ok=True)
    if (
        HERE.resolve() != HERE
        or HERE.stat().st_mode & 0o077
        or HERE.stat().st_uid != os.getuid()
    ):
        raise SystemExit("Dossier privé requis")
    install()
