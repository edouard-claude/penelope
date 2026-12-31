"""Conserver toute la source à froid dans un volume V2 chiffré, hors exécution."""

import hashlib
import json
import os
import plistlib
import shutil
import sqlite3
import subprocess
import sys
from contextlib import closing
from pathlib import Path

import migrate
import volume
from service import B, V
from volume import require

DEPOT = B / "backups/heritage"
MOUNT = DEPOT / "volume"
IMAGE = DEPOT / "source.sparsebundle"


def snapshot(source, dest):
    require(source.resolve() == source and not dest.exists(), "Chemin occupé")
    dest.mkdir()
    manifest = {}
    for folder, dirs, files in os.walk(source, onerror=fail):
        root = Path(folder)
        for name in dirs.copy() + files:
            f = root / name
            rel = str(f.relative_to(source))
            if rel in {"penelope.db", "penelope.db-shm", "penelope.db-wal"}:
                continue
            to = dest / rel
            if f.is_symlink():
                # Les cibles restent du texte dans le manifeste, jamais des liens actifs.
                manifest[rel] = {"lien": os.readlink(f)}
                if name in dirs:
                    dirs.remove(name)
            elif f.is_dir():
                require(not f.is_mount(), "Volume externe dans la source")
                to.mkdir()
                manifest[rel] = "directory"
            elif f.is_file():
                before = f.stat()
                shutil.copy2(f, to)
                manifest[rel] = sha(f)
                require(f.stat().st_mtime_ns == before.st_mtime_ns, "Source modifiée")
            else:
                require(rel.startswith("state/"), "Fichier spécial inconnu")
                manifest[rel] = "runtime"
    path = source / "penelope.db"
    require(path.resolve() == path, "Base redirigée")
    with (
        closing(migrate.connect(path)) as src,
        closing(sqlite3.connect(dest / path.name)) as dst,
    ):
        src.backup(dst)
        dst.execute("pragma journal_mode=delete")
    manifest[path.name] = sha(dest / path.name)
    (dest.parent / "inventory.json").write_text(migrate.dump(manifest))


def fail(error):
    raise error


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def verify(dest):
    manifest = json.loads((dest.parent / "inventory.json").read_text())
    count = 0
    for name, value in manifest.items():
        if isinstance(value, dict) or value == "runtime":
            continue
        p = dest / name
        require(p.resolve() == p and p.is_relative_to(dest), "Redirection")
        if value == "directory":
            require(p.is_dir(), "Dossier absent")
        else:
            require(sha(p) == value, "Empreinte incorrecte")
            count += 1
    with closing(migrate.connect(dest / "penelope.db")) as db:
        migrate.check(db)
        messages = db.execute("select count(*) from messages").fetchone()[0]
    return {
        "files": count,
        "entries": len(manifest),
        "messages": messages,
        "fingerprint": sha(dest.parent / "inventory.json"),
    }


def mounted():
    images = plistlib.loads(volume.run("info", "-plist"))["images"]
    return MOUNT.is_mount() and any(
        Path(i["image-path"]).resolve() == IMAGE
        and any(e.get("mount-point") == str(MOUNT) for e in i["system-entities"])
        for i in images
    )


def main():
    from telegram import exclusive

    require(exclusive(), "V1 doit être arrêtée")
    require(
        DEPOT.resolve() == DEPOT
        and IMAGE.resolve() == IMAGE
        and MOUNT.resolve() == MOUNT,
        "Dépôt redirigé",
    )
    DEPOT.mkdir(exist_ok=True, mode=0o700)
    MOUNT.mkdir(exist_ok=True, mode=0o700)
    require(
        not DEPOT.stat().st_mode & 0o077
        and not MOUNT.is_mount()
        and not any(MOUNT.iterdir()),
        "Dépôt occupé",
    )
    if not IMAGE.exists():
        volume.run(
            "create",
            "-quiet",
            "-size",
            "32g",
            "-type",
            "SPARSEBUNDLE",
            "-fs",
            "APFS",
            "-volname",
            "Penelope-V2-Archive",
            "-encryption",
            "AES-256",
            "-stdinpass",
            str(IMAGE),
            password=True,
            purpose=b"heritage",
        )
        IMAGE.chmod(0o700)
    volume.run(
        "attach",
        "-quiet",
        "-nobrowse",
        "-owners",
        "on",
        "-mountpoint",
        str(MOUNT),
        "-stdinpass",
        str(IMAGE),
        password=True,
        purpose=b"heritage",
    )
    try:
        require(mounted(), "Montage non vérifié")
        MOUNT.chmod(0o700)
        (MOUNT / ".metadata_never_index").touch(mode=0o600)
        profile = '(version 1)(allow default)(deny network*)(deny file-write* (subpath (param "V1")))'
        subprocess.run(
            [
                "/usr/bin/sandbox-exec",
                "-D",
                f"V1={V}",
                "-p",
                profile,
                sys.executable,
                "-B",
                __file__,
                "copy",
            ],
            check=True,
        )
    finally:
        volume.run("detach", "-quiet", str(MOUNT))
    require(not MOUNT.is_mount(), "Démontage incomplet")


if __name__ == "__main__":
    os.umask(0o077)
    if sys.argv[1:] == ["copy"]:
        require(mounted(), "Volume requis")
        final = MOUNT / "verified"
        if not final.exists():
            import tempfile

            tmp = Path(tempfile.mkdtemp(dir=MOUNT))
            snapshot(V, tmp / "profile")
            result = verify(tmp / "profile")
            tmp.rename(final)
        else:
            result = verify(final / "profile")
        (DEPOT / "verified.json").write_text(migrate.dump(result))
        print(result, flush=True)
    else:
        main()
