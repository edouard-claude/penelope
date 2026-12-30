"""Préparation sur copie privée, V1 arrêtée et ouverte en lecture seule."""

import datetime
import hashlib
import json
import re
import shutil
import sqlite3
import tomllib
from collections import Counter
from pathlib import Path

from migrate import BASE, DB, ROOT, SOURCE, check, dump, snapshot

# Les autorisations d'écriture sont réévaluées par la politique native V2.
OFFLINE = {"whatsapp", "x", "xcode"}
CREDENTIAL = re.compile(
    r'(?i)-----BEGIN [A-Z ]*PRIVATE KEY|(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-|AKIA|AIza)[\w-]{16,}|\d{7,}:\S{28,}|://[^/\s:]+:[^/\s@]+@|(?:bearer\s+|(?:password|access_token|api_key|client_secret|authorization)\s*[:=]\s*["\x27]?)[\w./+=-]{12,}'
)


def require(ok, why):
    if not ok:
        raise RuntimeError(why)


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def insert(db, table, row):
    keys = row.keys()
    fields = ",".join(keys)
    values = ",".join("?" for _ in keys)
    db.execute(
        f"insert into {table} ({fields}) values ({values})",
        tuple(row[k] for k in keys),
    )


def remap(text):
    return text.replace(str(SOURCE) + "/config/", str(ROOT / "config") + "/").replace(
        str(SOURCE) + "/", str(ROOT / "data") + "/"
    )


def save(path, body):
    path.parent.mkdir(exist_ok=True, parents=True)
    with path.open("xb") as f:
        f.write(body if isinstance(body, bytes) else body.encode())


def memory(src, db, data, stats):
    retired = set()
    omit = set()
    files = set()
    for row in src.execute("""select e.uid,e.file,e.text,e.retired_at,f.expire from mem_entries e
              left join mem_flags f using(uid)"""):
        if (
            row["retired_at"]
            or (row["expire"] and row["expire"] <= datetime.date.today().isoformat())
            or CREDENTIAL.search(row["text"])
        ):
            omit.add(row["uid"])
            retired.add(row["file"])
        else:
            files.add(row["file"])
    blocked = retired - files
    refs = []
    vault = SOURCE / "vault"
    for path in vault.rglob("*"):
        rel = path.relative_to(vault)
        if (
            rel.parts[0] in {".git", "inbox", "attachments", "log.md", ".gitignore"}
            or path.suffix != ".md"
            or str(rel) in blocked
        ):
            continue
        require(path.resolve() == path, "Redirection vault")
        raw = path.read_text()
        if str(rel) in retired:
            raw = "".join(
                line
                for line in raw.splitlines(keepends=True)
                if not any(uid in omit for uid in re.findall(r"[\w-]+", line))
            )
        if CREDENTIAL.search(raw):
            stats["documents_filtrés"] += 1
            raw = "".join(
                line
                for line in raw.splitlines(keepends=True)
                if not CREDENTIAL.search(line)
            )
        if rel.parts[0] == "sources":
            refs.append(raw)
        to = data / "vault" / rel
        if to.exists():
            if to.read_text() == raw:
                continue
            # Une fiche V2 a priorité. Ne pas écraser ses notes ou son frontal.
            save(data / "migration/conflits" / rel, raw)
            stats["conflits"] += 1
            continue
        save(to, raw)
        stats["documents"] += 1
    sources = "\n".join(refs)
    for path in (vault / "attachments").iterdir():
        require(path.resolve() == path and path.is_file(), "Pièce redirigée")
        if path.suffix == ".zip" or (
            path.name not in sources
            and sha(path) not in sources
            and "sources/" + path.stem + ".md" not in files
        ):
            continue
        require(path.resolve() == path and path.is_file(), "Pièce redirigée")
        if path.suffix in [".txt", ".md", ".vtt"] and CREDENTIAL.search(
            path.read_text(errors="replace")
        ):
            continue
        save(data / "vault/attachments" / path.name, path.read_bytes())
        stats["pièces"] += 1
    ids = set()
    for row in src.execute("select * from mem_entries where retired_at is null"):
        if row["uid"] in omit:
            continue
        require((data / "vault" / row["file"]).is_file(), "Fiche absente")
        insert(db, "mem_entries", row)
        ids.add(row["uid"])
    for table, col in [
        ("mem_provenance", "uid"),
        ("mem_flags", "uid"),
        ("mem_signals", "uid"),
        ("mem_links", "from_uid"),
        ("mem_fts", "uid"),
    ]:
        for row in src.execute("select * from " + table):
            if row[col] in ids:
                insert(db, table, row)
    stats["mémoire"] = len(ids)
    require(
        db.execute("select count(distinct uid) from mem_fts").fetchone()[0] == len(ids),
        "Index incomplet",
    )


def routines(src, db, data, stats):
    active = {r[0] for r in db.execute("select id from sessions where state='active'")}
    active.intersection_update(
        r[0] for r in src.execute("select id from sessions where state='active'")
    )
    reads = {
        r[0]
        for r in src.execute("select qualified,server from mcp_tools where risk='read'")
        if r[1] not in OFFLINE
    }
    for row in src.execute("select * from policies where revoked_at is null"):
        if (
            row["tool"] not in reads
            or row["window"] != "always"
            and (row["window"] != "session" or row["window_ref"] not in active)
            or CREDENTIAL.search(row["arg_match"] or "")
        ):
            stats["règles_non_reprises"] += 1
            continue
        insert(db, "policies", row)
        stats["règles"] += 1
    retained = set()
    for row in src.execute("select * from schedules where state in ('active','done')"):
        record = dict(row)
        target = json.loads(record["target"])
        require(
            not CREDENTIAL.search(record["target"] + record["spec"]),
            "Secret dans une tâche",
        )
        if row["state"] == "active":
            origin = target["origin"]
            matches = db.execute(
                "select id from sessions where state='active' and kind='chat' and tg_chat_id=? and tg_topic_id is ?",
                (origin["chat_id"], origin.get("topic_id")),
            ).fetchall()
            require(
                origin["channel"] == "telegram"
                and len(matches) == 1
                and row["kind"] in ("cron", "mcp_poll"),
                "Origine de tâche à revoir",
            )
            if target["origin_session"] != matches[0][0]:
                stats["fils_rapprochés"] += 1
                target["origin_session"] = matches[0][0]
            if "shell_exec" in target.get("prompt", ""):
                target["prompt"] = (
                    "Le shell est indisponible. En cas d’échec du connecteur, réessaie la lecture une fois, puis indique l’erreur sans afficher d’identifiants.\n"
                    + target["prompt"].replace(
                        'exécute shell_exec command="penelope mcp restart ent1"',
                        "réessaie la lecture MCP sans redémarrage",
                    )
                )
                require("shell_exec" not in target["prompt"], "Tâche incompatible")
            record["target"] = dump(target)
            # Le moteur V2 recalcule la prochaine occurrence à la reprise.
            record.update(state="paused", next_run=None)
            stats["tâches"] += 1
        record.update(last_error=None, alerted_reason=None)
        record["target"] = remap(record["target"])
        insert(db, "schedules", record)
        retained.add(record["id"])
    for row in src.execute("select * from seen_items"):
        if row["schedule_id"] in retained:
            insert(db, "seen_items", row)
            stats["curseurs"] += 1
    for file in (SOURCE / "workflows").glob("*.workflow.json"):
        require(file.resolve() == file, "Flux redirigé")
        raw = remap(file.read_text())
        if not CREDENTIAL.search(raw):
            save(data / "migration/workflows" / file.name, raw)
            stats["flux_inactifs"] += 1


def skills(data, stats):
    root = SOURCE / "skills"
    for f in root.rglob("*"):
        rel = f.relative_to(root)
        if (
            any(
                k.startswith(".") or k in ("node_modules", "__pycache__")
                for k in rel.parts
            )
            or ".bak." in f.name
            or not f.is_file()
        ):
            continue
        require(f.resolve() == f, "Compétence redirigée")
        blob = f.read_bytes()
        if b"\x00" not in blob:
            raw = remap(blob.decode())
            if f.name == "SKILL.md":
                raw = re.sub(r"(?m)^\s*- (?:shell_exec|git_push)\s*$", "", raw)
                if f.parent.name == "youtube-transcript":
                    raw = (Path(__file__).parent / "youtube.md").read_text()
                stats["compétences"] += 1
            if CREDENTIAL.search(raw):
                stats["ressources_filtrées"] += 1
                raw = "".join(
                    line
                    for line in raw.splitlines(keepends=True)
                    if not CREDENTIAL.search(line)
                )
            blob = raw.encode()
        save(data / "skills" / rel, blob)


def mailbridge():
    # Copie strictement déclarative. Les mots de passe restent dans le
    # trousseau du compte ou dans le fournisseur chiffré du daemon.
    name = ".config/mailbridge/accounts.json"
    src = Path.home() / name
    dst = BASE / "home" / name
    require(src.resolve() == src and dst.resolve() == dst, "Configuration redirigée")
    raw = src.read_text()
    cfg = json.loads(raw)
    allowed = {
        "accounts",
        "defaults",
        "timeout_seconds",
        "body_max_chars",
        "max_fetch",
        "label",
        "email",
        "smtp",
        "imap",
        "host",
        "port",
        "tls",
        "starttls",
        "auth",
        "id",
        "type",
        "keychain_account",
        "keychain_service",
        "env_variable",
    }

    def validate(value):
        if isinstance(value, dict):
            require(set(value) <= allowed, "Clé Mailbridge inconnue")
            for v in value.values():
                validate(v)
        if isinstance(value, list):
            for v in value:
                validate(v)

    validate(cfg)
    require(not CREDENTIAL.search(raw), "Configuration sensible")
    if dst.exists():
        require(dst.read_text() == raw, "Conflit Mailbridge")
    else:
        save(dst, raw)


def connectors(root, stats):
    manifest = {}
    for f in (SOURCE / "mcp.d").glob("*.toml"):
        require(f.resolve() == f, "Connecteur redirigé")
        text = remap(f.read_text())
        if tomllib.loads(text).get("command") == "penelope":
            text = re.sub(
                r'(?m)^command\s*=\s*"penelope"',
                f'command = "{BASE}/bin/penelope-v2"',
                text,
            )
            args = tomllib.loads(text)["args"]
            require(args == ["agenda-mcp"], "Commande d’agenda inconnue")
            text = re.sub(
                r"(?ms)^args\s*=\s*\[.*?\]",
                "args = " + dump(["--home", str(ROOT), *args]),
                text,
            )
        if f.stem in OFFLINE:
            text = (
                re.sub(r"(?m)^enabled\s*=\s*true", "enabled = false", text)
                if "enabled" in tomllib.loads(text)
                else "enabled = false\n" + text
            )
        if f.stem == "airbnb":
            # Réutilise le paquet installé, sans npx ni installation réseau.
            (package,) = (SOURCE / "mcp-data/airbnb").rglob(
                "mcp-server-airbnb/package.json"
            )
            modules = package.parents[2]
            require(
                modules.name == "node_modules" and package.resolve() == package,
                "Paquet inattendu",
            )
            out = root / "data/mcp-data/airbnb/node_modules"
            shutil.copytree(
                modules,
                out,
                ignore=lambda d, n: [
                    k for k in n if k.startswith(".") or (Path(d) / k).is_symlink()
                ],
            )
            entry = package.parent / "dist/index.js"
            script = (
                ROOT / "data/mcp-data/airbnb/node_modules" / entry.relative_to(modules)
            )
            require((root / script.relative_to(ROOT)).is_file(), "Paquet incomplet")
            text = re.sub(
                r"(?m)^command\s*=.*$", 'command = "/opt/homebrew/bin/node"', text
            )
            text = re.sub(
                r"(?ms)^args\s*=\s*\[.*?\]", "args = " + dump([str(script)]), text
            )
        cfg = tomllib.loads(text)
        require(
            not CREDENTIAL.search(text)
            and str(SOURCE) not in text
            and cfg.get("command") != "penelope",
            "Définition à revoir " + f.stem,
        )
        require(
            all("${SECRET:" in h for h in cfg.get("headers", {}).values()),
            "En-tête sans référence",
        )
        dest = root / "data/mcp.d" / f.name
        save(dest, text)
        manifest[f.name] = sha(dest)
        stats["connecteurs"] += 1
    path = root / "config/config.toml"
    config = path.read_text().replace(
        "context_window = 40960", "context_window = 98304"
    )
    from service import denied

    if "[sandbox]" not in config:
        config += '\n[sandbox]\nallow_keychain_for = ["mailbridge"]\nallow_full_for = ["safaridriver"]\n'
    config += "deny_read = " + dump(denied()) + "\n"
    require(
        tomllib.loads(config)["providers"]["local"]["context_window"] == 98304,
        "Contexte local",
    )
    path.write_text(config)
    return manifest


def prepare(root):
    data = root / "data"
    require(
        root != ROOT and root != SOURCE and root.resolve() == root,
        "Copie de travail requise",
    )
    stats = Counter()
    src = snapshot(SOURCE / "penelope.db")
    db = sqlite3.connect(root / DB)
    try:
        with db:
            require(
                not db.execute(
                    "select 1 from mem_entries union all select 1 from schedules union all select 1 from policies"
                ).fetchone(),
                "Conflit avec les données V2",
            )
            memory(src, db, data, stats)
            routines(src, db, data, stats)
            skills(data, stats)
            manifest = connectors(root, stats)
            check(db)
        print(dump(stats), flush=True)
        return manifest
    finally:
        src.close()
        db.close()
