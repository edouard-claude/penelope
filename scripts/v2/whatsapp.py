"""Transfert à froid du connecteur, depuis une source confinée en lecture seule."""

import contextlib
import os
import shutil
import sqlite3
import subprocess
import sys

from migrate import connect
from service import V
from volume import MOUNT, attached, require

SOURCE = V / "mcp-data/whatsapp"


def copy_database(src, dest):
    with (
        contextlib.closing(connect(src)) as reader,
        contextlib.closing(sqlite3.connect(dest)) as writer,
    ):
        reader.execute("begin")
        require(
            reader.execute("pragma quick_check").fetchall() == [("ok",)],
            "Base source à vérifier",
        )
        reader.backup(writer)
        require(
            writer.execute("pragma integrity_check").fetchall() == [("ok",)],
            "Échec de vérification",
        )
        table = {"session.db": "whatsmeow_device", "store.db": "messages"}[src.name]
        count = "select count(*) from " + table
        n = reader.execute(count).fetchone()[0]
        require(
            writer.execute(count).fetchone()[0] == n
            and (table != "whatsmeow_device" or n == 1),
            "Compte à vérifier",
        )
        print(table, n)


def offline():
    for name in ["wa-bridge", "wa-mcp"]:
        require(
            subprocess.run(
                ["/usr/bin/pgrep", "-x", name], stdout=subprocess.DEVNULL, check=False
            ).returncode
            == 1,
            "Connecteur déjà actif",
        )


def migrate():
    require(
        SOURCE.resolve() == SOURCE and MOUNT.resolve() == MOUNT and MOUNT.is_mount(),
        "Emplacement inattendu",
    )
    work = MOUNT / ".import"
    work.mkdir(mode=0o700)
    require(not (MOUNT / "accounts").exists(), "Destination existante")
    accounts = SOURCE / "accounts"
    require(accounts.resolve() == accounts and accounts.is_dir(), "Comptes absents")
    total = 0
    for account in accounts.iterdir():
        require(account.is_dir() and not account.is_symlink(), "Compte redirigé")
        dest = work / account.name
        dest.mkdir(mode=0o700)
        for name in ["session.db", "store.db"]:
            f = account / name
            require(f.is_file() and f.resolve() == f, "Base indisponible")
            copy_database(f, dest / name)
        for f in account.rglob("*"):
            require(not f.is_symlink(), "Média redirigé")
            if not f.is_file() or f.parent == account:
                continue
            to = dest / f.relative_to(account)
            to.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            shutil.copyfile(f, to)
            total += 1
    print("Médias", total)
    work.rename(MOUNT / "accounts")


if __name__ == "__main__":
    os.umask(0o077)
    if sys.argv[1:] == ["--read-only"]:
        migrate()
    else:
        from telegram import exclusive

        require(exclusive() and attached(), "Transfert non autorisé")
        offline()
        profile = '(version 1)(allow default)(deny file-write* (subpath (param "SOURCE")))(deny network*)'
        subprocess.run(
            [
                "/usr/bin/sandbox-exec",
                "-D",
                f"SOURCE={V}",
                "-p",
                profile,
                sys.executable,
                "-B",
                __file__,
                "--read-only",
            ],
            check=True,
        )
