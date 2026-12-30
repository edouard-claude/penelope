import contextlib
import shutil
import sqlite3
import sys
import tempfile
from pathlib import Path

base = Path.home() / ".local/penelope-v2"
sys.path.append(str(base))
import migrate
import port
import service
import telegram

assert telegram.exclusive()
service.guard()
with tempfile.TemporaryDirectory(dir=base / "tmp/port07") as tmp:
    root = Path(tmp)
    (root / "data").mkdir()
    shutil.copytree(service.R / "config", root / "config")
    shutil.copytree(service.R / "data/vault", root / "data/vault")
    with (
        contextlib.closing(migrate.connect(service.R / migrate.DB)) as src,
        contextlib.closing(sqlite3.connect(root / migrate.DB)) as dst,
    ):
        src.backup(dst)
    port.prepare(root)
