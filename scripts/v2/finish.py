"""Étape obligatoire du transfert actif. Simuler, appliquer à l'arrêt, vérifier."""

import contextlib
import json
import os
import plistlib
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import tomllib
from pathlib import Path

os.umask(0o077)
HERE = Path(__file__).resolve().parent
sys.path.append(str(Path.home() / ".local/penelope-v2"))
import migrate
import parity
import service
import telegram
import transfer
from port import require, sha

B, R, V = service.B, service.R, service.V
DEPOT = B / "backups/heritage"
READY = DEPOT / "prepared"
MARKER = B / "parity.json"
CFG = Path("config/config.toml")
DIRS = ["workspace", "workspaces", "media", "exports"]
os.environ["PENELOPE_HOME"] = str(R)


def ready():
    require(service.active and telegram.exclusive(), "V1 doit rester arrêtée")
    service.guard()
    require(
        DEPOT.resolve() == DEPOT and not DEPOT.stat().st_mode & 0o077, "Dépôt non privé"
    )
    require(
        (DEPOT / "source.sparsebundle").is_dir()
        and (DEPOT / "verified.json").is_file(),
        "Conservation chiffrée requise",
    )
    require(
        not MARKER.exists() and not MARKER.is_symlink(), "Déjà repris, utiliser verify"
    )
    with contextlib.closing(migrate.connect(R / migrate.DB)) as db:
        transfer.idle(db)
        require(
            not db.execute("select 1 from autonomy_stops").fetchone(), "Arrêt en cours"
        )


def secrets():
    from surface import rpc

    names = set(json.loads((V / "secret-names.json").read_text()))
    have = set(rpc("secret.list"))
    missing = names - have
    reserved = {
        "telegram_bot_token",
        "x_mot_de_passe",
        "runtime_pathlayer",
        "s3_access_key_id",
        "s3_secret_access_key",
        "openrouter_api_key",
        "x_user",
        "codex.oauth",
    }
    require(missing <= reserved, "Secret non rapproché")
    return {
        "source": len(names),
        "repris": len(names & have),
        "propres_au_profil": len(missing),
    }


def reconcile(src, db, root):
    report = {}
    report["couverture"] = parity.check_coverage(src, db)
    report["tâches"] = parity.check_tasks(src, db)
    report["règles"], report["shell"] = parity.policies(src, db)
    report["compétences"] = parity.skills(V, root / "data")
    parity.configuration(V, root / CFG)
    migrate.check(db)
    return report


def simulate():
    ready()
    report = {"coffre": secrets()}
    saved = json.loads((DEPOT / "verified.json").read_text())
    with contextlib.closing(migrate.connect(V / "penelope.db")) as src:
        tables = parity.inventory(src, V)
        require(tables["messages"] == saved["messages"], "Archive périmée")
        report.update(tables=len(tables), archive=saved["fingerprint"])
        with tempfile.TemporaryDirectory(dir=DEPOT) as t:
            test = Path(t)
            shutil.copytree(R / "data/skills", test / "data/skills")
            (test / "config").mkdir()
            shutil.copy2(R / CFG, test / CFG)
            with (
                contextlib.closing(migrate.connect(R / migrate.DB)) as live,
                contextlib.closing(sqlite3.connect(test / migrate.DB)) as tmp,
                tmp,
            ):
                live.backup(tmp)
                report["parité"] = reconcile(src, tmp, test)
                require(
                    reconcile(src, tmp, test) == report["parité"],
                    "Reprise non idempotente",
                )
                require(
                    tmp.execute(
                        "select count(*) from policies where revoked_at is null"
                    ).fetchone()[0]
                    >= report["parité"]["règles"].get("compatible", 0),
                    "Règles manquantes",
                )
            report["config"] = sha(test / CFG)
    READY.mkdir(exist_ok=True)
    require(READY.resolve() == READY, "Préparation redirigée")
    report["fichiers"] = parity.workfiles(V, READY)
    report["empreinte"] = migrate.digest(migrate.hashes(READY))
    report["service"] = sha(HERE / "service.py")
    report["profile"] = "workspace-write"
    (DEPOT / "simulation.json").write_text(migrate.dump(report))
    print(migrate.dump(report), flush=True)


def cycle(op):
    subprocess.run([B / "service.py", op, "daemon", "surface"], check=True, timeout=235)


def compare(db, report):
    # Le rapprochement doit être vide sur une copie du profil réellement redémarré.
    with (
        contextlib.closing(migrate.connect(V / "penelope.db")) as src,
        contextlib.closing(sqlite3.connect(":memory:")) as tmp,
    ):
        db.backup(tmp)
        require(len(parity.inventory(src, V)) == report["tables"], "Inventaire modifié")
        before = tmp.total_changes
        require(
            parity.check_coverage(src, tmp) == report["parité"]["couverture"],
            "Couverture modifiée",
        )
        require(
            parity.check_tasks(src, tmp) == report["parité"]["tâches"],
            "Destinations à vérifier",
        )
        rules, shell = parity.policies(src, tmp)
        require(
            tmp.total_changes == before
            and rules == report["parité"]["règles"]
            and shell == report["parité"]["shell"],
            "Autorisations divergentes",
        )
        expected = {
            f.parent.name
            for f in (V / "skills").glob("*/SKILL.md")
            if f.parent.name != "youtube-transcript"
            and re.search(r"(?m)^\s*- shell_exec\s*$", f.read_text())
        }
        actual = {
            r[0]
            for r in db.execute(
                "select name from skills where valid and instr(allowed_tools,'shell_exec')"
            )
        }
        require(expected <= actual, "Dépendance shell d’une compétence perdue")
    return True


def diagnostics():
    import cli_probe

    with contextlib.closing(migrate.connect(R / migrate.DB)) as db:
        prompts = " ".join(
            json.loads(r[0]).get("prompt", "")
            for r in db.execute("select target from schedules where state='active'")
        )
    names = [
        cli
        for cli, pattern in (
            ("gh", r"\b(?:gh|github)\b"),
            ("glab", r"\b(?:glab|gitlab)\b"),
        )
        if re.search(pattern, prompts, re.IGNORECASE)
    ]
    return cli_probe.check(service, names)


def verify():
    from surface import rpc

    require(
        service.active
        and telegram.exclusive()
        and service.running("daemon")
        and service.running("surface"),
        "Services indisponibles",
    )
    report = json.loads(MARKER.read_text())
    require(
        (DEPOT / "source.sparsebundle").is_dir()
        and json.loads((DEPOT / "verified.json").read_text())["fingerprint"]
        == report["archive"],
        "Archive vérifiée introuvable",
    )
    require(
        report["profile"] in ("workspace-write", "full")
        and sha(B / "service.py") == report["service"],
        "Lanceur inattendu",
    )
    service.guard()
    env = plistlib.loads((B / "daemon.plist").read_bytes())["EnvironmentVariables"]
    require(
        env["PENELOPE_DISABLED_TOOLS"] == service.exclusions()
        and "shell_exec" not in service.exclusions()
        and all(env.get(k) == v for k, v in service.shell_environment().items()),
        "Outils indisponibles",
    )
    with contextlib.closing(migrate.connect(R / migrate.DB)) as db:
        migrate.check(db)
        compare(db, report)
        counts = dict(
            db.execute("""select window,count(*) from policies
             where revoked_at is null and tool='shell_exec' group by window""")
        )
        expected = report["parité"]["shell"]
        for k in ["always", "session"]:
            require(
                counts.get(k, 0) >= expected.get(k + "_compatible", 0),
                "Règles shell manquantes",
            )
        require(
            not db.execute("select 1 from skills where not valid").fetchone(),
            "Compétence invalide",
        )
        require(
            db.execute(
                "select count(*) from schedules where state='active'"
            ).fetchone()[0]
            >= report["parité"]["tâches"]["actives"],
            "Tâche absente",
        )
        require(
            not db.execute(
                "select 1 from mcp_servers where state='auth_required'"
            ).fetchone(),
            "Autorisation à renouveler",
        )
        print(
            "Contrôle",
            counts,
            "compétences avec shell",
            db.execute(
                "select count(*) from skills where instr(allowed_tools,'shell_exec')"
            ).fetchone()[0],
            "coffre",
            secrets(),
            flush=True,
        )
    require(rpc("secret.list"), "Coffre indisponible")


def apply():
    ready()
    report = json.loads((DEPOT / "simulation.json").read_text())
    require(
        report["service"] == sha(HERE / "service.py")
        and report["coffre"] == secrets()
        and report["empreinte"] == migrate.digest(migrate.hashes(READY)),
        "Simulation périmée",
    )
    for name in DIRS:
        dest = R / "data" / name
        require(
            not dest.is_symlink() and (not dest.exists() or not any(dest.iterdir())),
            "Fichiers V2 à rapprocher",
        )
    release = Path(tempfile.mkdtemp(prefix="parity-", dir=B / "backups"))
    shutil.copy2(B / "service.py", release / "service.py")
    moved = []
    snap = None
    print("Retour", release.name, flush=True)
    restarted = False
    try:
        cycle("stop")
        ready()
        snap = migrate.backup(R, release)
        with (
            contextlib.closing(migrate.connect(V / "penelope.db")) as src,
            contextlib.closing(sqlite3.connect(R / migrate.DB)) as db,
            db,
        ):
            db.execute("begin immediate")
            require(
                reconcile(src, db, R) == report["parité"]
                and sha(R / CFG) == report["config"],
                "Différence depuis la simulation",
            )
        for name in DIRS:
            if (READY / name).is_dir():
                dest = R / "data" / name
                if dest.exists():
                    dest.rename(release / name)
                (READY / name).rename(dest)
                moved.append(name)
        temp = release / "new"
        shutil.copy2(HERE / "service.py", temp)
        temp.chmod(0o700)
        temp.replace(B / "service.py")
        MARKER.write_text(migrate.dump(report))
        service.guard()
        cycle("start")
        restarted = True
        time.sleep(4)
        verify()
    except BaseException:
        # Aucun retour brutal une fois que le daemon a pu acquitter des tours.
        if (
            snap
            and not restarted
            and not service.live("daemon")
            and not service.running("daemon")
        ):
            MARKER.unlink(missing_ok=True)
            shutil.copy2(release / "service.py", B / "service.py")
            for name in moved:
                (R / "data" / name).rename(READY / name)
                if (release / name).exists():
                    (release / name).rename(R / "data" / name)
            for rel in [CFG, migrate.DB, Path("data/skills")]:
                (R / rel).rename(release / rel.name)
                original = snap / "profile" / rel
                if original.is_dir():
                    shutil.copytree(original, R / rel)
                else:
                    shutil.copy2(original, R / rel)
            for suffix in ("-wal", "-shm"):
                side = Path(str(R / migrate.DB) + suffix)
                if side.exists():
                    side.rename(release / side.name)
        cycle("start")
        raise


def account(candidate, expected):
    # Sélection explicite du compte après validation de la version qui
    # applique les décisions réseau même avec le profil full.
    require(
        telegram.exclusive()
        and service.active
        and candidate.resolve() == candidate
        and candidate.is_file()
        and sha(candidate) == expected,
        "Candidat non vérifié",
    )
    subprocess.run(["codesign", "--verify", candidate], check=True)
    report = json.loads(MARKER.read_text())
    require(
        report["profile"] == "workspace-write"
        and sha(B / "service.py") == report["service"],
        "Point de départ différent",
    )
    service.guard()
    with contextlib.closing(migrate.connect(R / migrate.DB)) as db:
        transfer.idle(db)
        compare(db, report)
    dest = Path(tempfile.mkdtemp(prefix="account-", dir=B / "backups"))
    targets = [
        B / "service.py",
        B / "finish.py",
        B / "bin/penelope-v2",
        R / CFG,
        MARKER,
    ]
    for path in targets:
        require(path.resolve() == path and path.is_file(), "Fichier redirigé")
        shutil.copy2(path, dest / path.name)
    print("Retour", dest.name, flush=True)

    def install(path, from_path):
        tmp = dest / "new"
        shutil.copy2(from_path, tmp)
        tmp.replace(path)

    touched = False
    try:
        cycle("stop")
        with contextlib.closing(migrate.connect(R / migrate.DB)) as db:
            transfer.idle(db)
        require(
            telegram.exclusive() and sha(R / CFG) == sha(dest / "config.toml"),
            "Configuration modifiée",
        )
        config = (
            (R / CFG)
            .read_text()
            .replace('default_profile = "workspace-write"', 'default_profile = "full"')
        )
        sb = tomllib.loads(config)["sandbox"]
        require(
            sb["default_profile"] == "full" and sb["shell_network"] is False,
            "Profil inattendu",
        )
        touched = True
        install(B / "service.py", HERE / "service.py")
        install(B / "finish.py", HERE / "finish.py")
        install(B / "bin/penelope-v2", candidate)
        (R / CFG).write_text(config)
        report.update(
            profile="full",
            network_guard=expected,
            config=sha(R / CFG),
            service=sha(B / "service.py"),
        )
        MARKER.write_text(migrate.dump(report))
        service.guard()
        service.exclusions()
        cycle("start")
        time.sleep(4)
        verify()
    except BaseException:
        if touched:
            cycle("stop")
            # Aucun retour de la base et aucun rejeu des messages.
            for path in targets:
                install(path, dest / path.name)
        cycle("start")
        raise


def audit():
    verify()
    blocked = diagnostics()
    report = json.loads(MARKER.read_text())
    print(
        migrate.dump(
            {
                "règles": report["parité"]["règles"],
                "accès_cli_non_validés": blocked,
                "état": "incomplet" if blocked else "contrôles_passés",
            }
        )
    )
    if blocked:
        sys.exit(2)


def complete():
    # Ne pas refaire le transfert ni ressusciter un droit révoqué lors d'une vérification.
    if not MARKER.exists():
        import preserve

        require(service.active and telegram.exclusive(), "Transfert préalable requis")
        preserve.main()
        simulate()
        apply()
    audit()


if __name__ == "__main__":
    {
        "simulate": simulate,
        "apply": apply,
        "verify": verify,
        "account": lambda: account(Path(sys.argv[2]), sys.argv[3]),
        "audit": audit,
        "complete": complete,
    }[sys.argv[1]]()
