"""Rapprochement V1/V2. Pas de réactivation d'ancien travail ni de droit par analogie."""

import json
import re
import sqlite3
import tomllib
from collections import Counter
from pathlib import Path

import migrate
import port
from port import require

# Inventaire explicite. Toute nouvelle famille exige une décision de migration.
FAMILIES = {
    "application": """sessions messages lcm_nodes lcm_edges artifacts episodes kv
        mem_entries mem_vec mem_links mem_provenance mem_signals mem_candidates
        mem_history mem_flags mem_evidence skills policies schedules seen_items
        mcp_servers mcp_tools workflows""",
    "historique": """events turn_queue effects llm_requests usage dream_runs
        approval_requests workflow_runs workflow_step_log workflow_items tg_updates
        tg_outbox tg_actions config_generations subsystem_apply_results event_purges
        message_context prompt_snapshots tool_jobs approval_samples""",
    "reconstruit": """schema_migrations projections_session embeddings_cache mcp_tools_vec
        mcp_resources_cache sqlite_sequence""",
    "inactif": """leases intents intent_vec mcp_tasks oauth_clients oauth_state tg_topics
        tg_render_mode quiet_queue purge_files""",
}
TOP = {
    "artifacts",
    "backups",
    "config",
    "exports",
    "hooks.d",
    "mcp-data",
    "mcp.d",
    "media",
    "outgoing",
    "pathlayer-monitor",
    "penelope.db",
    "penelope.db-shm",
    "penelope.db-wal",
    "secret-names.json",
    "secret-names.lock",
    "skills",
    "state",
    "templates",
    "vault",
    "venvs",
    "workflows",
    "workspace",
    "workspaces",
}
NATIVE = {
    "shell_exec",
    "fs_edit",
    "fs_write",
    "git_branch",
    "git_clone",
    "git_commit",
    "http_fetch",
    "mem_note",
    "mem_remember",
    "schedule_create",
    "schedule_delete",
    "send_file",
    "send_message",
    "session_metadata",
    "skill_patch",
    "skill_propose",
    "sub_agent_spawn",
    "tool_call",
    "job_cancel",
}


def inventory(src, source):
    tables = set().union(*(s.split() for s in FAMILIES.values()))
    report = {}
    for (name,) in src.execute("select name from sqlite_master where type='table'"):
        require(
            name in tables
            or re.fullmatch(
                r"(messages|mem|mcp_tools)_fts(_(data|idx|content|docsize|config))?",
                name,
            ),
            "Table non classée",
        )
        report[name] = src.execute(f'select count(*) from "{name}"').fetchone()[0]
    require(not {p.name for p in source.iterdir()} - TOP, "Dossier V1 non classé")
    require(
        not any(report.get(t) for t in FAMILIES["inactif"].split()),
        "État supplémentaire à qualifier",
    )
    return report


def bindings(db):
    return {
        r[0]: tuple(r[1:])
        for r in db.execute(
            "select id,kind,tg_chat_id,tg_topic_id from sessions where state='active' and kind='chat'"
        )
    }


def tools(db):
    return {
        r[0]: (r[1], r[2], json.loads(r[3]))
        for r in db.execute("select qualified,server,risk,input_schema from mcp_tools")
    }


def safe_schema(old, new):
    # Changer une description ne modifie pas les arguments acceptés.
    def contract(value):
        if isinstance(value, list):
            return [contract(x) for x in value]
        if isinstance(value, dict):
            return {
                k: (
                    {key: contract(arg) for key, arg in v.items()}
                    if k == "properties" and isinstance(v, dict)
                    else contract(v)
                )
                for k, v in value.items()
                if k not in ("description", "title", "examples")
            }
        return value

    return old[:2] == new[:2] and contract(old[2]) == contract(new[2])


def disposition(p, sessions, before, after, disabled):
    tool = p["tool"]
    if p["revoked_at"] is not None:
        return "révoquée"
    if p["window"] == "session":
        if p["window_ref"] not in sessions:
            return "session_terminée_ou_différente"
    elif p["window"] != "always":
        return "temporaire"
    require(
        p["scope"] == "tool" and p["decision"] == "auto" and tool,
        "Nature d’autorisation inconnue",
    )
    raw = p["arg_match"] or ""
    if port.CREDENTIAL.search(raw):
        return "sensible"
    if tool == "git_push" or re.search(r"\bgit\s+push\b", raw):
        return "push_exclu"
    if tool.startswith("workflow_"):
        return "moteur_retiré"
    if tool.startswith("mcp__"):
        if tool not in before or tool not in after or after[tool][0] in disabled:
            return "outil_absent"
        if not safe_schema(before[tool], after[tool]):
            return "contrat_modifié"
    elif tool == "config_set":
        path = json.loads(raw)["path"]
        if path.startswith(("sandbox.", "tools.shell_", "models.", "mcp.callback_")):
            return "profil_distinct"
    else:
        require(tool in NATIVE, "Outil natif non classé")
    if raw:
        match = json.loads(raw)
        if tool == "shell_exec":
            if "$powers" in match:
                grant = match["$powers"]
                require(
                    set(grant) == {"powers", "paths", "hosts", "judged"},
                    "Pouvoir inconnu",
                )
                prefix = str(migrate.SOURCE) + "/workspace"
                grant["paths"] = [
                    str(migrate.ROOT / "data/workspace") + path[len(prefix) :]
                    if path == prefix or path.startswith(prefix + "/")
                    else path
                    for path in grant["paths"]
                ]
                if str(migrate.SOURCE) in migrate.dump(match):
                    return "chemin_hors_profil"
                if match != json.loads(raw):
                    p["arg_match"] = migrate.dump(match)
            else:
                require(
                    set(match) == {"command", "network"}
                    and match["network"] is True
                    and set(match["command"]) == {"$cmd_prefix"}
                    and bool(match["command"]["$cmd_prefix"]),
                    "Filtre de commande inconnu",
                )
    return "compatible"


def policies(src, db):
    src.row_factory = db.row_factory = sqlite3.Row
    target = bindings(db)
    sessions = {sid for sid, addr in bindings(src).items() if target.get(sid) == addr}
    before, after = tools(src), tools(db)
    disabled = {
        r[0] for r in db.execute("select name from mcp_servers where state='disabled'")
    }
    stats, shell = Counter(), Counter()
    for row in src.execute("select * from policies"):
        p = dict(row)
        state = disposition(p, sessions, before, after, disabled)
        current = db.execute("select * from policies where id=?", (p["id"],)).fetchone()
        if current:
            if current["revoked_at"] is not None:
                if state == "compatible":
                    state = "révoquée"
            else:
                require(
                    all(current[k] == v for k, v in p.items() if k != "hits"),
                    "Conflit d’autorisation",
                )
                if state != "compatible":
                    # Ne jamais laisser passer un droit transféré par un import moins strict.
                    require(
                        state
                        in (
                            "contrat_modifié",
                            "session_terminée_ou_différente",
                            "outil_absent",
                        ),
                        "Autorisation incompatible déjà présente",
                    )
                    db.execute(
                        "update policies set revoked_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') where id=?",
                        (p["id"],),
                    )
        elif state == "compatible":
            port.insert(db, "policies", p)
        stats[state] += 1
        if p["tool"] == "shell_exec" and p["revoked_at"] is None:
            shell[p["window"] + "_" + state] += 1
    require(
        stats.total() == src.execute("select count(*) from policies").fetchone()[0],
        "Droits non rapprochés",
    )
    return dict(stats), dict(shell)


def skills(source, target):
    counts = Counter()
    for f in (source / "skills").glob("*/SKILL.md"):
        dest = target / "skills" / f.parent.name / f.name
        require(
            f.resolve() == f and dest.resolve() == dest and dest.is_file(),
            "Compétence absente",
        )
        if f.parent.name == "youtube-transcript":
            counts["lecteur_isolé"] += 1
            continue
        raw = port.remap(f.read_text())
        require(not port.CREDENTIAL.search(raw), "Compétence sensible")
        raw = re.sub(r"(?m)^\s*- git_push\s*$", "", raw)
        if dest.read_text() != raw:
            require(
                re.sub(r"(?m)^\s*- shell_exec\s*$", "", raw) == dest.read_text(),
                "Compétence V2 modifiée",
            )
            dest.write_text(raw)
        counts["conformes"] += 1
    return dict(counts)


def configuration(source, path):
    src = tomllib.loads((source / "config/config.toml").read_text())
    raw = path.read_text()
    config = tomllib.loads(raw)
    require(
        not set(src)
        - {
            "owner",
            "telegram",
            "providers",
            "models",
            "budget",
            "context",
            "memory",
            "mcp",
            "runners",
            "sandbox",
            "observability",
            "tools",
            "workflows",
            "upgrade",
            "voice",
            "backup",
            "digest",
        },
        "Section V1 inconnue",
    )
    # Les chemins, profils de modèle, l'updater, le canal, le coffre et les
    # sauvegardes sont propres à la cible. Préserver toute valeur V2 explicite.
    for key in ("budget", "context", "memory", "runners", "digest", "tools"):
        if key in config:
            continue
        raw += f"\n[{key}]\n"
        for name, value in src[key].items():
            if isinstance(value, dict) or name in (
                "ci_hosts",
                "vault_path",
                "vault_git_remote",
                "vault_git_autocommit",
                "shell",
            ):
                continue
            require(
                re.fullmatch("[a-z_0-9]+", name)
                and not port.CREDENTIAL.search(str(value)),
                "Réglage sensible",
            )
            raw += name + " = " + migrate.dump(value) + "\n"
    sb = config["sandbox"]
    require(
        sb.get("default_profile", "workspace-write") == "workspace-write"
        and not sb.get("shell_network", False),
        "Profil trop ouvert",
    )
    extra = [
        str(Path.home() / name)
        for name in (
            ".cloudflared",
            ".config/glab-cli",
            "Library/Application Support/glab-cli",
            ".local/penelope-v2/tmp/parity07",
        )
    ]
    missing = [path for path in extra if path not in sb["deny_read"]]
    if missing:
        raw, n = re.subn(
            r"(?m)^deny_read\s*=\s*\[.*\]$",
            lambda _: "deny_read = " + migrate.dump(sb["deny_read"] + missing),
            raw,
        )
        require(n == 1, "Protection du profil ambiguë")
    added = {"default_profile": "workspace-write", "shell_network": False}
    added["workspaces"] = [
        port.remap(p)
        for p in src["sandbox"]["workspaces"]
        if p == str(source / "workspace")
        or p == str(Path.home() / "Downloads/penelope")
    ]
    lines = "".join(
        k + " = " + migrate.dump(v) + "\n" for k, v in added.items() if k not in sb
    )
    raw = raw.replace("[sandbox]\n", "[sandbox]\n" + lines, 1)
    cfg = tomllib.loads(raw)
    require(
        cfg["sandbox"]["shell_network"] is False
        and cfg["sandbox"]["default_profile"] == "workspace-write",
        "Réseau ou profil inattendu",
    )
    path.write_text(raw)


# Les répertoires de travail contiennent aussi des environnements, caches,
# identifiants et téléchargements. Leur original reste dans le volume chiffré.
SKIP = {
    "node_modules",
    "__pycache__",
    "target",
    "venv",
    "vendor",
    ".venv",
    ".git",
    "dist",
    ".gocache",
    "build",
    "site-packages",
    "__MACOSX",
}
PRIVATE = re.compile(
    r"(?i)(?:^\.|oauth|cookie|access[-_]?key|passw|secret|credential|token|private[-_]?key|id_rsa|id_ed25519|\.pem$|\.key$|\.p12$|\.db(?:-|$)|\.sqlite|\.zip$|\.tar|\.gz$|\.bak$)"
)
MEDIA = {
    ".png",
    ".jpeg",
    ".jpg",
    ".webp",
    ".gif",
    ".pdf",
    ".mp3",
    ".ogg",
    ".wav",
    ".mp4",
    ".m4a",
    ".aiff",
    ".mov",
    ".heic",
    ".webm",
}


def workfiles(source, target):
    import os
    import shutil

    stats = Counter()

    def fail(e):
        raise e

    for area in ("workspace", "workspaces", "media", "exports"):
        start = source / area
        if not start.exists():
            continue
        require(start.resolve() == start and not start.is_mount(), "Source redirigée")
        for root, dirs, files in os.walk(start, onerror=fail):
            for d in dirs.copy():
                p = Path(root) / d
                if d in SKIP or PRIVATE.search(d) or p.is_symlink() or p.is_mount():
                    dirs.remove(d)
                    stats["répertoires_archivés"] += 1
            for name in files:
                f = Path(root) / name
                if f.is_symlink() or not f.is_file() or PRIVATE.search(name):
                    stats["fichiers_archivés"] += 1
                    continue
                if f.suffix.lower() not in MEDIA:
                    if f.stat().st_size > 6 * 1024**2:
                        stats["fichiers_archivés"] += 1
                        continue
                    try:
                        raw = f.read_text()
                    except UnicodeError:
                        stats["fichiers_archivés"] += 1
                        continue
                    if "\x00" in raw or port.CREDENTIAL.search(raw):
                        stats["fichiers_archivés"] += 1
                        continue
                to = target / f.relative_to(source)
                require(to.resolve() == to, "Redirection dans les fichiers")
                if to.exists():
                    require(port.sha(to) == port.sha(f), "Conflit de fichier")
                else:
                    to.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(f, to)
                    to.chmod(0o700 if f.stat().st_mode & 0o100 else 0o600)
                    require(port.sha(to) == port.sha(f), "Copie incomplète")
                stats[area] += 1
    return dict(stats)


def check_tasks(src, db):
    counts = Counter()
    old = {r[0] for r in src.execute("select id from schedules where state='active'")}
    for task, spec, target in src.execute(
        "select id,spec,target from schedules where state='active'"
    ):
        row = db.execute(
            "select spec,target,state from schedules where id=?", (task,)
        ).fetchone()
        require(
            row
            and row[2] == "active"
            and json.loads(row[0]) == json.loads(port.remap(spec)),
            "Planification absente ou fréquence modifiée",
        )
        new = json.loads(row[1])
        expected = json.loads(port.remap(target))
        require(expected["origin"] == new["origin"], "Destination différente")
        expected["origin_session"] = new["origin_session"]
        if expected != new:
            prefix = "Le shell est indisponible. En cas d’échec du connecteur, réessaie la lecture une fois, puis indique l’erreur sans afficher d’identifiants.\n"
            expected["prompt"] = expected["prompt"].replace(
                'exécute shell_exec command="penelope mcp restart ent1"',
                "réessaie la lecture MCP sans redémarrage",
            )
            if new["prompt"].startswith(prefix):
                new["prompt"] = new["prompt"].removeprefix(prefix)
                db.execute(
                    "update schedules set target=? where id=?",
                    (migrate.dump(new), task),
                )
            require(expected == new, "Consigne divergente")
            counts["repli_sans_redémarrage_v1"] += 1
        counts["actives"] += 1
    require(counts["actives"] == len(old), "Tâche manquante")
    return dict(counts)


def check_coverage(src, db):
    stats = {}
    for table, field, clause in (
        ("sessions", "id", "kind='chat'"),
        ("skills", "name", "valid"),
        ("mcp_servers", "name", "1"),
        ("mem_entries", "uid", "retired_at is null"),
    ):
        old = {r[0] for r in src.execute(f"select {field} from {table} where {clause}")}
        new = {r[0] for r in db.execute(f"select {field} from {table} where {clause}")}
        if table == "mem_entries":
            import datetime

            expired = {
                r[0]
                for r in src.execute(
                    "select uid from mem_flags where expire<=?",
                    (datetime.date.today().isoformat(),),
                )
            }
            filtered = {
                uid
                for uid, text in src.execute(
                    "select uid,text from mem_entries where retired_at is null"
                )
                if uid not in new and port.CREDENTIAL.search(text)
            }
            stats["mémoire_archivée"] = len(old - new)
            old -= expired | filtered
        require(old <= new, "Source non couverte " + table)
        stats[table] = len(old)
    return stats
