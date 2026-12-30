"""Import local, sans accès réseau. Python 3.11+, SQLite FTS5, profil arrêté."""

import argparse
import contextlib
import datetime
import hashlib
import json
import os
import re
import shutil
import sqlite3
import sys
import tempfile
import time
import uuid
from collections import Counter
from pathlib import Path

HOME = Path.home()
BASE = HOME / ".local/penelope-v2"
ROOT = HOME / ".penelope-v2-local"
SOURCE = HOME / "Library/Application Support/Penelope"
DB = Path("data/penelope.db")
GROUPS = {"chat", "memory", "history"}
SECRET = re.compile(
    r"(?i)(?:-----BEGIN|(?:authorization|cookie|jeton|passwd|clef|identifiants?|credential|client_secret|x-api-key)\s*[:=]|(?:ssh-rsa|ssh-ed25519)\s|bearer\s+\S+|(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-|AKIA|AIza)[\w-]{12,}|\d{7,}:\S{25,}|-----BEGIN .*PRIVATE|(?:token|password|secret|api.?key|passphrase|mot de passe|clé api)\W{0,12}[\w./+=-]{6,}|://\S+:\S+@|[\w+/=-]{46,})"
)


def clean(s):
    return bool(s and s.strip() and not SECRET.search(s))


def dump(v):
    return json.dumps(v, sort_keys=True, ensure_ascii=False, separators=(",", ":"))


def digest(obj):
    return hashlib.sha256(dump(obj).encode()).hexdigest()


def check(db):
    if (
        db.execute("pragma integrity_check").fetchall()[0][0] != "ok"
        or db.execute("pragma foreign_key_check").fetchone()
    ):
        raise ValueError("Intégrité SQLite")


def connect(path):
    c = sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)
    c.execute("pragma query_only=on")
    return c


def snapshot(path):
    with contextlib.closing(connect(path)) as src:
        db = sqlite3.connect(":memory:")
        db.row_factory = sqlite3.Row
        src.backup(db)
        check(db)
        return db


def files(root):
    # Ne jamais extraire les bases d’un volume chiffré dans une sauvegarde
    # du profil, ni suivre un point de montage externe.
    def fail(error):
        raise error

    for directory, dirs, names in os.walk(root, onerror=fail):
        parent = Path(directory)
        for item in dirs.copy():
            child = parent / item
            if child.is_symlink():
                raise ValueError("Lien refusé")
            if child.is_mount():
                dirs.remove(item)
        for item in sorted(names):
            p = parent / item
            if p.is_symlink() or not p.is_file() or p.stat().st_nlink != 1:
                raise ValueError("Fichier spécial ou partagé")
            yield p.relative_to(root)


def surface_running(root):
    import socket

    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(0.5)
        return s.connect_ex(str(root.with_suffix(".surface"))) == 0


def validate(root):
    if (
        root.resolve() != root
        or root.with_suffix(".surface").is_socket()
        and surface_running(root)
        or root == SOURCE
        or SOURCE in root.parents
        or (root / ".penelope-v2").read_bytes() != b"2\n"
        or not (root / DB).is_file()
        or (root / "state/rpc.sock").exists()
        or root.stat().st_mode & 0o077
    ):
        raise ValueError("Profil V2 isolé et arrêté requis")
    list(files(root))


def hashes(root):
    result = {}
    for name in files(root):
        with open(root / name, "rb") as f:
            result[str(name)] = hashlib.file_digest(f, "sha256").hexdigest()
    return result


def verify(folder):
    if (
        folder.is_symlink()
        or (folder / "profile").is_symlink()
        or (folder / "manifest.json").is_symlink()
    ):
        raise ValueError("Sauvegarde redirigée")
    if hashes(folder / "profile") != json.loads((folder / "manifest.json").read_text()):
        raise ValueError("Empreintes invalides")
    with contextlib.closing(connect(folder / "profile" / DB)) as c:
        check(c)


def backup(root, base):
    validate(root)
    base.mkdir(mode=0o700, parents=True, exist_ok=True)
    if (
        base.resolve() != base
        or base.stat().st_mode & 0o077
        or base.is_relative_to(root)
    ):
        raise ValueError("Dépôt non privé")
    dest = Path(tempfile.mkdtemp(dir=base, prefix="snapshot-"))
    out = dest / "profile"
    for name in files(root):
        if (
            name.parts[0] in ("logs", "cache", "state")
            or str(name).startswith(str(DB) + "-")
            or name.name.endswith(".lock")
        ):
            continue
        (out / name).parent.mkdir(parents=True, exist_ok=True)
        if name == DB:
            with (
                contextlib.closing(connect(root / DB)) as src,
                contextlib.closing(sqlite3.connect(out / DB)) as dst,
            ):
                src.backup(dst)
                dst.execute("pragma journal_mode=delete")
                check(dst)
        else:
            shutil.copy2(root / name, out / name)
    (dest / "manifest.json").write_text(dump(hashes(out)))
    verify(dest)
    return dest


def restore(folder, base):
    verify(folder)
    new = Path(tempfile.mkdtemp(prefix="restored-", dir=base))
    shutil.copytree(folder / "profile", new, dirs_exist_ok=True)
    if hashes(new) != json.loads((folder / "manifest.json").read_text()):
        raise ValueError("Copie incomplète")
    validate(new)
    with contextlib.closing(connect(new / DB)) as c:
        check(c)
    return new


def stamp(s):
    return int(datetime.datetime.fromisoformat(s).timestamp() * 1000)


def thread(sid):
    return "ui-" + str(uuid.uuid5(uuid.NAMESPACE_URL, "penelope:local:v1:" + sid))


def legacy_projects(src):
    # Les noms de sujets V1 ne prouvent pas un droit de partage entre fils.
    projects = {}
    for sid, raw in src.execute("""
        select id,v from sessions join kv on k='session.project.'||id
        where kind='chat' and json_valid(v) and json_type(v,'$.project')='text'
    """):
        value = json.loads(raw)
        name = value["project"]
        if not clean(name) or len(name) > 120 or not name.isprintable():
            name = "Archive " + digest(sid)[:12]
        how = value.get("how")
        projects[sid] = {
            "project": name,
            "how": how
            if how in ("sujet", "titre", "message", "explicite")
            else "archive",
        }
    return projects


def rows(src, groups, counts, preferences=None):
    projects = legacy_projects(src) if groups & {"chat", "memory"} else {}
    if "chat" in groups:
        # Créer le registre sans transformer une inférence de titre en autorisation
        # d'accès aux autres conversations portant ce titre.
        for name in sorted({item["project"] for item in projects.values()}):
            pid = "0" + digest(["legacy-project", name])[:25]
            yield "projects", name, {"id": pid, "name": name}
        for r in src.execute(
            "select * from sessions where kind='chat' order by created_at"
        ):
            sid = r["id"]
            if not re.fullmatch(r"s_[A-Za-z0-9]{26}", sid):
                raise ValueError("Identifiant V1")
            title = r["title"] if clean(r["title"]) else "Archive V1"
            yield (
                "sessions",
                sid,
                {
                    "id": sid,
                    "kind": "chat",
                    "title": title,
                    "created_at": r["created_at"],
                    "updated_at": r["updated_at"],
                    "parent_id": r["parent_id"],
                    "state": r["state"],
                    "closed_at": r["closed_at"],
                },
            )
            if sid in projects:
                yield (
                    "bindings",
                    sid,
                    {
                        "k": "session.project." + sid,
                        "v": dump(projects[sid]),
                    },
                )
            if r["tg_topic_id"] is not None:
                yield (
                    "topics",
                    sid,
                    {
                        "session": sid,
                        "topic": digest([r["tg_chat_id"], r["tg_topic_id"]]),
                    },
                )
            for m in src.execute(
                "select * from messages where session_id=? and role in ('user','assistant') order by seq",
                (sid,),
            ):
                v = json.loads(m["content"])
                text = "\n".join(
                    b["text"] for b in v["blocks"] if b.get("type") == "text"
                )
                if m["sealed"] == 2 or m["compacted"] or not clean(text):
                    continue
                yield (
                    "messages",
                    [sid, m["seq"]],
                    {
                        "session_id": sid,
                        "seq": m["seq"],
                        "role": m["role"],
                        "content": dump(
                            {
                                "blocks": [{"type": "text", "text": text}],
                                "tool_calls": [],
                            }
                        ),
                        "tokens_est": m["tokens_est"],
                        "ts": m["ts"],
                        "episode": m["episode"],
                    },
                )
    if "memory" in groups:
        for r in src.execute("""select e.*,p.observed_at,p.session_id,p.origin from mem_entries e
            join mem_provenance p using(uid) where e.retired_at is null and e.statut='active'
            and not exists(select 1 from mem_provenance newer where newer.supersedes_uid=e.uid)"""):
            if r["projet"] or not clean(r["text"]):
                continue
            yield (
                "observations",
                r["uid"],
                {
                    "scope": "legacy:" + r["session_id"]
                    if r["session_id"] in projects
                    else "owner",
                    "source": "v1",
                    "account": "local",
                    "conversation": digest(r["session_id"]),
                    "reference": digest(r["uid"]),
                    "version": digest(r["text"]),
                    "origin": "external",
                    "category": "fact",
                    "entity": digest(r["slug"]),
                    "observed_ms": stamp(r["observed_at"]),
                    "confidence": 40,
                    "excerpt": r["text"],
                    "state": "fresh",
                },
            )
    if "history" in groups:
        # Préférences indicatives seulement. Le modèle actif reste celui de la V2.
        if preferences:
            yield "preferences", "models", preferences
        for kind, sql in (
            (
                "schedules",
                "select id,kind,spec,target,state,last_run,next_run,runs from schedules where state!='deleted'",
            ),
            ("missions", "select k id,v from kv where k like 'mission.%'"),
            (
                "rules",
                "select id,scope,decision,created_at,hits from policies where revoked_at is null",
            ),
            (
                "skills",
                "select name id,version,body_hash,updated_at from skills where valid",
            ),
            (
                "connectors",
                "select name id,transport,state,tool_count,calls from mcp_servers",
            ),
            (
                "effects",
                "select id,kind,state,attempts,created_at,updated_at from effects",
            ),
            ("runs", "select id,state,started_at,finished_at from workflow_runs"),
            (
                "approvals",
                "select id,kind,risk,state,created_at,decided_at from approval_requests",
            ),
        ):
            for r in src.execute(sql):
                item = dict(r)
                key = item.pop("id")
                if kind == "missions":
                    v = json.loads(item["v"])
                    item = {
                        k: v.get(k)
                        for k in (
                            "state",
                            "created_at",
                            "updated_at",
                            "deadline",
                            "timezone",
                            "turns",
                        )
                    }
                if kind == "schedules" and SECRET.search(dump(item)):
                    # Conserver l’état et les dates sans importer le corps ou la cible.
                    for field in ("target", "spec"):
                        item[field] = {"fingerprint": digest(item[field])}
                    counts["redacted_schedules"] += 1
                    yield kind, key, item
                    continue
                if SECRET.search(dump(item)) and kind != "skills":
                    counts["sensitive_history"] += 1
                    continue
                yield kind, key, item


def lookup(db, table, key):
    col = {"observations": "fingerprint", "kv": "k"}.get(table, "id")
    row = db.execute(f"select * from {table} where {col}=?", (key,)).fetchone()
    return dict(row) if row else None


def target_hash(row):
    # Le premier démarrage scelle le préfixe, sans en modifier le contenu.
    if row.get("sealed") == 1:
        row = dict(row, sealed=0)
    return digest({k: v for k, v in row.items() if k not in ("vector", "model")})


def reconcile(src, db, groups, simulate=False, interrupt=None, preferences=None):
    now = time.time_ns() // 1000000
    version = src.execute("select max(version) from schema_migrations").fetchone()[0]
    if version not in ("0032_memory_evidence", "0033_purge_files"):
        raise ValueError("Schéma V1 inconnu")
    if (
        db.execute("select max(version) from schema_migrations").fetchone()[0]
        != "0038_reservations"
    ):
        raise ValueError("Schéma V2 inconnu")
    db.row_factory = sqlite3.Row
    db.execute("pragma foreign_keys=on")
    counts = Counter(
        conflicts=0,
        errors=0,
        added=0,
        changed=0,
        identical=0,
        removed=0,
        projects=0,
        missions=0,
        schedules=0,
    )
    counts["all_messages"] = src.execute("select count(*) from messages").fetchone()[0]
    seen = set()
    db.execute("begin immediate")
    try:
        for statement in Path(__file__).with_name("import.sql").read_text().split(";"):
            if statement.strip():
                db.execute(statement)
        db.execute("insert or ignore into autonomy_stops values('*',?)", (now,))
        if "memory" in groups:
            db.execute(
                "insert or ignore into personal_sources values('owner','v1','local',365,1,1)"
            )
        blocked = set()
        continuations = {}
        sealed = {
            x[0]
            for x in db.execute(
                "select distinct session_id from events where kind like 'conv.%'"
            )
        }
        for kind, source, value in rows(src, groups, counts, preferences):
            key = digest([kind, source])
            counts[kind] += 1
            seen.add(key)
            table = (
                kind
                if kind in ("sessions", "messages", "observations")
                else "v1_preview"
            )
            if kind == "projects":
                table = "personal_projects"
                if db.execute(
                    "select 1 from personal_projects where name=? and id<>?",
                    (value["name"], value["id"]),
                ).fetchone():
                    counts["conflicts"] += 1
                    continue
            if kind == "bindings":
                if source in blocked:
                    counts["conflicts"] += 1
                    continue
                table = "kv"
            if table == "v1_preview":
                value = {"id": key, "kind": kind, "payload": dump(value)}
            original = digest(value)
            prev = db.execute(
                "select * from v1_import where source_id=?", (key,)
            ).fetchone()
            target = prev["target"] if prev else value.get("id", value.get("k", key))
            if kind == "observations":
                if value["scope"].startswith("legacy:"):
                    db.execute(
                        "insert or ignore into personal_sources values(?,'v1','local',365,1,1)",
                        (value["scope"],),
                    )
                    counts["scoped"] += 1
                if db.execute(
                    "select 1 from personal_tombstones where fingerprint=?", (key,)
                ).fetchone():
                    counts["forgotten"] += 1
                    continue
                value.update(fingerprint=key, saved_ms=now, checked_ms=now)
            if kind == "messages" and value["session_id"] in blocked:
                counts["conflicts"] += 1
                continue
            current = lookup(db, table, target)
            if (
                prev
                and current
                and original == prev["source_hash"]
                and target_hash(current) == prev["target_hash"]
            ):
                counts["identical"] += 1
                continue
            if (
                prev and (not current or target_hash(current) != prev["target_hash"])
            ) or (not prev and current):
                counts["conflicts"] += 1
                if kind == "sessions" and (not prev or not current):
                    blocked.add(source)
                continue
            if prev and kind in ("bindings", "projects"):
                # Un rattachement modifié doit être revu avant tout changement de périmètre.
                counts["conflicts"] += 1
                continue
            if prev and kind == "observations" and current["scope"] != value["scope"]:
                # Changer de périmètre pourrait rendre un souvenir privé accessible.
                counts["conflicts"] += 1
                continue
            if kind == "messages" and current and current["sealed"]:
                counts["conflicts"] += 1
                continue
            if kind == "messages" and not prev and source[0] in sealed:
                # Ne jamais étendre un conv.import déjà scellé. Un fil enfant par lot.
                parent = source[0]
                if parent not in continuations:
                    sid = "s_0" + key[:25].upper()
                    db.execute(
                        """insert into sessions(id,kind,title,created_at,updated_at,parent_id)
                        select ?,'chat','Suite V1 · '||coalesce(title,''),?,?,id from sessions where id=?""",
                        (sid, value["ts"], value["ts"], parent),
                    )
                    record = lookup(db, "sessions", sid)
                    db.execute(
                        "insert into v1_import values(?,?,?,1,?,?,?,?)",
                        (
                            "sessions",
                            digest(["continuation", key]),
                            version,
                            key,
                            target_hash(record),
                            sid,
                            now,
                        ),
                    )
                    continuations[parent] = sid
                    counts["continuations"] += 1
                value["session_id"] = continuations[parent]
            if (
                kind == "messages"
                and not prev
                and db.execute(
                    "select 1 from messages where session_id=? and seq=?",
                    (value["session_id"], value["seq"]),
                ).fetchone()
            ):
                counts["conflicts"] += 1
                continue
            if prev:
                if kind == "observations":
                    if db.execute(
                        "select 1 from observation_links where parent=?",
                        (current["id"],),
                    ).fetchone():
                        counts["conflicts"] += 1
                        continue
                    value.update(vector=None, model=None)
                    db.execute("delete from obs_fts where rowid=?", (current["id"],))
                    value["revision"] = current["revision"] + 1
                col = "fingerprint" if kind == "observations" else "id"
                db.execute(
                    f"update {table} set "
                    + ",".join(k + "=?" for k in value)
                    + f" where {col}=?",
                    (*value.values(), target),
                )
                counts["changed"] += 1
            else:
                cur = db.execute(
                    f"insert into {table} ("
                    + ",".join(value)
                    + ") values ("
                    + ",".join("?" for _ in value)
                    + ")",
                    tuple(value.values()),
                )
                if kind == "messages":
                    target = str(cur.lastrowid)
                counts["added"] += 1
            if kind == "observations" and prev:
                db.execute(
                    "insert into obs_fts(rowid,excerpt,entity) values(?,?,?)",
                    (current["id"], value["excerpt"], value["entity"]),
                )
            if kind == "messages":
                if prev:
                    db.execute(
                        "delete from messages_fts where msg_id=?", (int(target),)
                    )
                db.execute(
                    "insert into messages_fts(content,session_id,msg_id) values(?,?,?)",
                    (
                        json.loads(value["content"])["blocks"][0]["text"],
                        value["session_id"],
                        int(target),
                    ),
                )
            db.execute(
                "insert or replace into v1_import values(?,?,?,1,?,?,?,?)",
                (
                    kind,
                    key,
                    version,
                    original,
                    target_hash(lookup(db, table, target)),
                    target,
                    now,
                ),
            )
            if interrupt:
                interrupt(counts)
        # Une disparition ne doit pas faire revivre un souvenir ou un ancien message.
        for prev in list(
            db.execute(
                "select * from v1_import where kind in ('observations','messages','projects','bindings')"
            )
        ):
            table, key, target = prev["kind"], prev["source_id"], prev["target"]
            if (
                key in seen
                or ("memory" if table == "observations" else "chat") not in groups
            ):
                continue
            if table in ("projects", "bindings"):
                counts["conflicts"] += 1
                continue
            cur = lookup(db, table, target)
            if not cur or cur.get("pending"):
                continue
            if cur.get("sealed"):
                counts["conflicts"] += 1
                continue
            if target_hash(cur) != prev["target_hash"]:
                counts["conflicts"] += 1
                continue
            if table == "observations":
                db.execute(
                    "insert or ignore into personal_tombstones values(?)", (key,)
                )
                db.execute(
                    "update observations set pending=1 where fingerprint=?", (key,)
                )
            else:
                db.execute("delete from messages_fts where msg_id=?", (int(target),))
                db.execute("delete from messages where id=?", (target,))
            counts["removed"] += 1
        check(db)
        counts["excluded_messages"] = counts["all_messages"] - counts["messages"]
        if simulate:
            db.rollback()
        else:
            db.commit()
    except BaseException:
        db.rollback()
        raise
    return dict(counts, integrity="ok", schema=version)


def rollback(root, folder, base):
    # La copie remplacée reste disponible intégralement. Aucun écrasement en place.
    validate(root)
    staged = restore(folder, base)
    old = base / ("before-rollback-" + uuid.uuid4().hex)
    if staged.stat().st_dev != root.stat().st_dev:
        raise ValueError("Volumes différents")
    root.rename(old)
    try:
        staged.rename(root)
    except BaseException:
        old.rename(root)
        raise
    return old


def main():
    os.umask(0o077)
    p = argparse.ArgumentParser()
    p.add_argument(
        "operation",
        choices=[
            "inventory",
            "simulate",
            "import",
            "verify",
            "backup",
            "restore",
            "check",
            "rollback",
        ],
    )
    p.add_argument("--groups", default="chat,memory,history")
    p.add_argument("--backup", type=Path)
    a = p.parse_args()
    groups = set(a.groups.split(","))
    if not groups <= GROUPS:
        p.error("Groupes invalides")
    folder = BASE / "backups"
    if BASE.resolve() != BASE or folder.resolve() != folder:
        raise ValueError("Dépôt redirigé")
    if a.operation in ("restore", "verify", "rollback"):
        if not a.backup or a.backup.resolve().parent != folder:
            p.error("Sauvegarde V2 requise")
        verify(a.backup)
        if a.operation == "restore":
            print(restore(a.backup, folder))
        elif a.operation == "rollback":
            print(rollback(ROOT, a.backup, folder))
        else:
            print("ok")
        return
    if a.operation == "backup":
        print(backup(ROOT, folder))
        return
    t = time.monotonic()
    import tomllib

    prefs = {}
    cfgpath = SOURCE / "config/config.toml"
    if "history" in groups and cfgpath.is_file() and cfgpath.resolve() == cfgpath:
        cfg = tomllib.loads(cfgpath.read_text())
        prefs["models"] = {
            k: v
            for k, v in cfg.get("models", {}).get("aliases", {}).items()
            if k
            in (
                "fast",
                "main",
                "reasoning",
                "summarizer",
                "embedding",
                "stt",
                "tts",
                "vision",
                "image",
            )
            and isinstance(v, str)
            and re.fullmatch(r"(?:local|openrouter):[a-zA-Z0-9_.:/-]{1,120}", v)
            and clean(v)
            and not v.startswith("local:/")
        }
        for section, names in [
            ("voice", ("response", "reply_in_kind", "speed_percent")),
            ("owner", ("language", "timezone")),
        ]:
            for k in names:
                v = cfg.get(section, {}).get(k)
                if v is not None and clean(str(v)) and len(str(v)) <= 48:
                    prefs[k] = v
    with contextlib.closing(snapshot(SOURCE / "penelope.db")) as src:
        if a.operation == "inventory":
            print(dump(Counter(k for k, _, _ in rows(src, groups, Counter(), prefs))))
            return
        validate(ROOT)
        dry = a.operation != "import"
        if not dry:
            print("Sauvegarde vérifiée", backup(ROOT, folder), flush=True)
        with contextlib.closing(
            snapshot(ROOT / DB)
            if dry
            else sqlite3.connect((ROOT / DB).as_uri() + "?mode=rw", uri=True)
        ) as db:
            report = reconcile(src, db, groups, dry, preferences=prefs)
            print(
                dump(
                    dict(
                        report, elapsed_ms=round(1000 * (time.monotonic() - t)), dry=dry
                    )
                )
            )
            if a.operation == "check" and any(
                report[k] for k in ["conflicts", "added", "changed", "removed"]
            ):
                sys.exit(2)


if __name__ == "__main__":
    # Même la forme Python directe passe par le confinement en lecture seule.
    if sys.argv[1:2] != ["--sandboxed"]:
        os.execv(
            str(Path(__file__).with_name("migration")), ["migration", *sys.argv[1:]]
        )
    del sys.argv[1]
    main()
