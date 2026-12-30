"""Bascule du MBP après la simulation. Le service actif ne sert jamais de brouillon."""

import contextlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

os.umask(0o077)
stage = Path(__file__).resolve().parent
base = Path.home() / ".local/penelope-v2"
sys.path.append(str(base))
import migrate
import port
import service
import telegram
import transfer
from port import require, sha

R = service.R
JOBS = ["mlx", "telegram", "daemon", "surface"]


def cycle(action):
    subprocess.run([base / "service.py", action, *JOBS], check=True, timeout=320)


def check_idle():
    require(telegram.exclusive(), "V1 non désactivée")
    with contextlib.closing(migrate.connect(R / migrate.DB)) as db:
        transfer.idle(db)
        require(
            db.execute("select scope from autonomy_stops").fetchall() == [("*",)],
            "Arrêt global attendu",
        )


def activate(expected):
    require(
        stage == base / "tmp/port07" and not service.active,
        "Installation déjà effectuée ou chemin différent",
    )
    check_idle()
    service.guard()
    require(sha(stage / "penelope-v2") == expected, "Empreinte du binaire")
    subprocess.run(["codesign", "--verify", stage / "penelope-v2"], check=True)
    require(
        sha(service.BIN)
        == "2d7b768d86b8078d418821ce4ac4391b88b1bb85a5fa0d5889b1d376f63000c3",
        "Autre version installée",
    )
    os.environ["PENELOPE_HOME"] = str(R)
    from surface import rpc

    require(len(rpc("secret.list")) >= 21, "Coffre incomplet")
    release = base / "backups" / ("port-" + str(int(time.time())))
    release.mkdir()
    scripts = [
        "service.py",
        "models.py",
        "captions.py",
        "transfer.py",
        "bin/penelope-v2",
    ]
    for path in scripts:
        shutil.copy2(base / path, release / Path(path).name)
    old = release / "previous"
    print("Préparation", release.name, flush=True)
    try:
        cycle("stop")
        check_idle()
        snap = migrate.backup(R, release)
        candidate = migrate.restore(snap, release)
        manifest = port.prepare(candidate)
        port.mailbridge()
        require(len(manifest) == 22, "Inventaire différent")
        migrate.validate(candidate)
        check_idle()
        R.rename(old)
        candidate.rename(R)
        for path in scripts:
            target = base / path
            new = release / "install"
            shutil.copy2(stage / target.name, new)
            new.chmod(
                0o700
                if path in ("bin/penelope-v2", "service.py", "transfer.py")
                else 0o600
            )
            new.replace(target)
        service.manifest.write_text(json.dumps(manifest))
        start = time.time()
        cycle("start")
    except BaseException:
        cycle("stop")
        if old.exists():
            if R.exists():
                R.rename(release / "failed")
            old.rename(R)
            service.manifest.unlink(missing_ok=True)
            for path in scripts:
                shutil.copy2(release / Path(path).name, base / path)
        cycle("start")
        print("Retour au profil précédent", flush=True)
        raise
    for _ in range(60):
        probe = json.loads((base / "telegram/getUpdates.json").read_text())
        if probe["at"] >= start and probe["status"] == 200 and telegram.exclusive():
            print("Canal exclusif vérifié, planifications en pause", flush=True)
            return
        time.sleep(1)
    raise RuntimeError("Sondage à contrôler avant reprise")


if __name__ == "__main__":
    activate(sys.argv[1])
