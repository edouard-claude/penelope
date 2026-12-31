#!/opt/homebrew/bin/python3.14 -B
"""Transfert exclusif du canal Telegram du MBP. Ne modifie ni la base ni le plist V1."""

import contextlib
import hashlib
import json
import os
import plistlib
import secrets
import sqlite3
import subprocess as sp
import sys
import time
import tomllib
from pathlib import Path

from migrate import DB, backup, check, connect, digest, target_hash, validate
from service import DOMAIN, B, R, V, live, running
from telegram import DIR, exclusive

os.umask(0o077)
LABEL = "com.penelope.daemon"
SERVICE = DOMAIN + "/" + LABEL
PLIST = Path.home() / "Library/LaunchAgents" / f"{LABEL}.plist"
CONFIG = R / "config/config.toml"
FLAG = DIR / "enabled"


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def call(*args, check_code=True):
    return sp.run(
        args, check=check_code, stdout=sp.DEVNULL, stderr=sp.DEVNULL
    ).returncode


def lifecycle(op, *targets):
    sp.run([B / "service.py", op, *targets], check=True)


def source(stopped=False):
    # Les lectures sur la V1 passent par un processus confiné, y compris hors daemon.
    profile = "(version 1)(allow default)(deny file-write*)(deny network*)"
    r = sp.run(
        [
            "/usr/bin/sandbox-exec",
            "-p",
            profile,
            sys.executable,
            "-B",
            __file__,
            "read",
            "closed" if stopped and exclusive() else "live",
        ],
        capture_output=True,
        timeout=35,
        check=False,
    )
    require(r.returncode == 0, "V1 non disponible ou occupée")
    return json.loads(r.stdout)


def idle(db):
    for sql in [
        "select 1 from turn_queue where state in ('pending','leased')",
        "select 1 from approval_requests where state='pending'",
        "select 1 from effects where state in ('unknown','dispatching')",
        "select 1 from tg_outbox where state not in ('sent','failed')",
        "select 1 from tg_updates where processed not in (0,1) or (processed=0 and length(payload)>2)",
        "select 1 from kv where k like 'tg.held.%' and length(v)>2",
    ]:
        require(not db.execute(sql).fetchone(), "Travail en cours")


def read_only():
    path = V / "penelope.db"
    # Une fermeture propre peut retirer le WAL et le SHM. L'option immutable
    # ne sert jamais sur le daemon actif ou quand il reste des pages WAL.
    if (
        sys.argv[-1] == "closed"
        and not (V / "state/rpc.sock").exists()
        and not Path(str(path) + "-wal").exists()
    ):
        conn = sqlite3.connect(path.as_uri() + "?mode=ro&immutable=1", uri=True)
        conn.execute("pragma query_only=on")
    else:
        conn = connect(path)
    with contextlib.closing(conn) as db:
        db.execute("begin")
        idle(db)
        offset = int(db.execute("select v from kv where k='tg.offset'").fetchone()[0])
        last = db.execute(
            "select coalesce(max(update_id),0) from tg_updates"
        ).fetchone()[0]
        require(offset > last and offset > 0, "Curseur non acquitté")
        bindings = list(
            db.execute("""select id,tg_chat_id,tg_topic_id from sessions
            where state='active' and kind='chat' and tg_chat_id is not null""")
        )
        require(
            len({(a, b) for _, a, b in bindings}) == len(bindings), "Sujets ambigus"
        )
        return {"offset": offset, "bindings": bindings}


def with_owner(original, owner):
    # En l’absence de fuseau déclaré, laisser le même défaut au noyau.
    block = "telegram_user_id = " + str(owner["telegram_user_id"])
    if "timezone" in owner:
        block += "\ntimezone = " + json.dumps(owner["timezone"], ensure_ascii=False)
    return original.replace("telegram_user_id = 12345", block)


def prepare():
    require(DIR.resolve() == DIR, "Répertoire redirigé")
    DIR.mkdir(mode=0o700, exist_ok=True)
    require(
        DIR.stat().st_uid == os.getuid() and not DIR.stat().st_mode & 0o077,
        "Dossier non privé",
    )
    require(
        not FLAG.exists() and not (DIR / "passive.toml").exists(),
        "Transfert déjà préparé",
    )
    require(live("daemon") and live("surface"), "V2 inactive")
    require(call("launchctl", "print", SERVICE, check_code=False) == 0, "V1 inactive")
    require(plistlib.loads(PLIST.read_bytes())["Label"] == LABEL, "Service inconnu")
    cfg = tomllib.loads((V / "config/config.toml").read_text())
    tg = cfg["telegram"]
    require(
        tg["mode"] == "polling"
        and tg["token"] == "${SECRET:telegram_bot_token}"
        and tg["api_base"].rstrip("/") == "https://api.telegram.org",
        "Canal inattendu",
    )
    original = CONFIG.read_text()
    require(
        tomllib.loads(original)["telegram"] == {"quiet_hours": ""},
        "Config V2 différente",
    )
    owner = cfg["owner"]
    require(owner["telegram_user_id"] > 0, "Propriétaire absent")

    def fmt(v):
        return json.dumps(v, ensure_ascii=False)

    local = with_owner(original, owner)
    args = {
        "token": "${SECRET:telegram_local_v2}",
        "mode": "polling",
        "api_base": "http://127.0.0.1:18285",
        "poll_timeout_s": 12,
        "tool_trace": "off",
    }
    for k in [
        "topics",
        "rich_messages",
        "quiet_hours",
        "allowed_chats",
        "rate_per_chat_per_s",
        "draft_interval_ms",
        "max_fragments",
    ]:
        if k in tg:
            args[k] = tg[k]
    block = "\n".join(k + " = " + fmt(v) for k, v in args.items())
    block += "\n[telegram.home]\n" + "\n".join(
        k + " = " + fmt(v)
        for k, v in tg.get("home", {}).items()
        if k in ("chat", "topic") and isinstance(v, int)
    )
    local = local.replace('quiet_hours = ""', block)
    converted = tomllib.loads(local)
    require(
        converted["owner"]["telegram_user_id"] == owner["telegram_user_id"]
        and converted["telegram"]["allowed_chats"] == tg["allowed_chats"],
        "Droits différents",
    )
    current = source()
    with contextlib.closing(connect(R / DB)) as db:
        idle(db)
        for sid, _, _ in current["bindings"]:
            require(
                db.execute(
                    "select 1 from sessions where id=? and state='active' and kind='chat'",
                    (sid,),
                ).fetchone(),
                "Fil à réconcilier",
            )
        require(
            not db.execute("select 1 from kv where k='tg.offset'").fetchone(),
            "V2 déjà initialisée",
        )
    os.environ["PENELOPE_HOME"] = str(R)
    from surface import rpc

    require("fichier chiffré" in rpc("secret.backend")["backend"], "Coffre V2 requis")
    client = secrets.token_hex(32)
    require(
        rpc("secret.set", name="telegram_local_v2", value=client)["stored"],
        "Échec du coffre",
    )
    (DIR / "client.sha256").write_text(hashlib.sha256(client.encode()).hexdigest())
    (DIR / "active.toml").write_text(local)
    (DIR / "passive.toml").write_text(original)
    print("Préparation vérifiée, fils actifs", len(current["bindings"]))


def bind(snapshot):
    validate(R)
    with contextlib.closing(
        sqlite3.connect((R / DB).as_uri() + "?mode=rw", uri=True)
    ) as db:
        db.row_factory = sqlite3.Row
        db.execute("begin immediate")
        idle(db)
        for sid, chat, topic in snapshot["bindings"]:
            row = db.execute(
                "select * from sessions where id=? and kind='chat' and state='active'",
                (sid,),
            ).fetchone()
            require(row and row["tg_chat_id"] is None, "Conflit du fil")
            key = digest(["sessions", sid])
            old = db.execute(
                "select target_hash from v1_import where kind='sessions' and source_id=? and target=?",
                (key, sid),
            ).fetchone()
            require(old and old[0] == target_hash(dict(row)), "Conflit de provenance")
            db.execute(
                "update sessions set tg_chat_id=?,tg_topic_id=? where id=?",
                (chat, topic, sid),
            )
            updated = dict(row, tg_chat_id=chat, tg_topic_id=topic)
            db.execute(
                "update v1_import set target_hash=? where kind='sessions' and source_id=?",
                (target_hash(updated), key),
            )
        db.execute(
            "insert into kv(k,v) values('tg.offset',?)", (str(snapshot["offset"]),)
        )
        db.execute("insert or ignore into kv(k,v) values('tg.onboard.proposed','1')")
        check(db)
        db.commit()


def config_from(name):
    tmp = CONFIG.with_suffix(".new")
    with tmp.open("x") as f:
        f.write((DIR / name).read_text())
    tmp.replace(CONFIG)


def resume_v1():
    require(
        not FLAG.exists() and not running("telegram") and not live("telegram"),
        "Canal V2 encore actif",
    )
    call("launchctl", "enable", SERVICE)
    if call("launchctl", "print", SERVICE, check_code=False) != 0:
        call("launchctl", "bootstrap", DOMAIN, PLIST)
    for _ in range(60):
        if (V / "state/rpc.sock").is_socket():
            return
        time.sleep(0.5)
    raise RuntimeError("Contrôler le daemon V1")


def back():
    require(FLAG.exists() and exclusive(), "Canal non transféré")
    with contextlib.closing(connect(R / DB)) as db:
        idle(db)
    lifecycle("disable-login")
    lifecycle("stop", "telegram", "daemon", "surface")
    if (B / "activated.json").exists():
        # Après transfert intégral, aucun redémarrage de V2 avec la V1 active.
        lifecycle("stop", "mlx", "audio")
        if (B / "whatsapp.sparsebundle").exists():
            from volume import detach

            detach()
        FLAG.rename(DIR / "retired")
        resume_v1()
        return
    FLAG.rename(DIR / "retired")
    config_from("passive.toml")
    resume_v1()
    lifecycle("start")


def activate():
    require(
        not FLAG.exists()
        and not (DIR / "retired").exists()
        and not running("telegram"),
        "Canal déjà utilisé",
    )
    require(
        CONFIG.read_bytes() == (DIR / "passive.toml").read_bytes(),
        "Configuration modifiée",
    )
    source()
    lifecycle("stop", "daemon", "surface")
    disabled = False
    try:
        snap = backup(R, B / "backups")
        (DIR / "backup").write_text(str(snap))
        snap1 = source()
        call("launchctl", "disable", SERVICE)
        disabled = True
        call("launchctl", "bootout", SERVICE, check_code=False)
        for _ in range(90):
            if exclusive() and not (V / "state/rpc.sock").exists():
                break
            time.sleep(0.5)
        require(exclusive() and not (V / "state/rpc.sock").exists(), "V1 encore active")
        final = source(stopped=True)
        require(snap1 == final, "Activité au moment de la bascule")
        bind(final)
        config_from("active.toml")
        FLAG.write_text(str(final["offset"]))
        print("V1 suspendue, curseur repris, fils", len(final["bindings"]), flush=True)
        lifecycle("start")
        start = time.time()
        for _ in range(55):
            f = DIR / "getUpdates.json"
            if (
                f.exists()
                and f.stat().st_mtime >= start - 15
                and json.loads(f.read_text())["status"] == 200
            ):
                print("Réception Telegram V2 vérifiée", flush=True)
                return
            time.sleep(1)
        raise RuntimeError("Sondage V2 non confirmé")
    except BaseException:
        if FLAG.exists():
            lifecycle("stop", "telegram", "daemon", "surface")
            FLAG.rename(DIR / "retired")
        config_from("passive.toml")
        if disabled:
            resume_v1()
        lifecycle("start")
        raise


if __name__ == "__main__":
    require(Path(__file__).resolve().parent == B, "Installation V2 requise")
    op = sys.argv[1]
    if op == "read":
        require(not sys.stdout.isatty(), "Réservé au transfert")
        print(json.dumps(read_only()))
    else:
        {"prepare": prepare, "activate": activate, "back": back}[op]()
