"""Observation passive du profil local macOS. Aucune génération ni écriture dans Pénélope."""

import ctypes as ct
import datetime as dt
import hashlib
import itertools
import json
import math
import os
import re
import socket
import sqlite3
import statistics
import subprocess
import sys
import time
import tomllib
from contextlib import closing
from pathlib import Path

os.umask(0o077)
HOME = Path.home()
HERE = Path(__file__).resolve().parent
PROFILE = HOME / ".penelope-v2-local"
BASE = HOME / ".local/penelope-v2"
SOURCE = PROFILE / "data/penelope.db"
SAMPLES = HERE / "metrics.sqlite"
TZ = None  # datetime utilise le fuseau du Mac à la date mesurée.
JOBS = ("daemon", "mlx", "telegram", "surface", "audio")
DOMAIN = f"gui/{os.getuid()}"


def command(*args):
    return subprocess.run(
        args,
        check=False,
        timeout=6,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
    ).stdout


def cpu_ticks():
    lib = ct.CDLL("/usr/lib/libSystem.B.dylib")
    ticks = (ct.c_uint32 * 4)()
    size = ct.c_uint32(4)
    if (
        lib.host_statistics(lib.mach_host_self(), 3, ticks, ct.byref(size)) != 0
        or size.value != 4
    ):
        raise ValueError("CPU")
    return list(ticks)


def cpu_pct(old, new):
    delta = [(b - a) % (2**32) for a, b in zip(old, new)]
    if not sum(delta):
        return None
    return round(100 * (1 - delta[2] / sum(delta)), 1)


def hardware():
    vm = command("/usr/bin/vm_stat")
    page = int(re.search(r"page size of (\d+)", vm)[1])

    def count(key):
        return int(re.search(key + r":\s+(\d+)", vm)[1])

    swap = command("/usr/sbin/sysctl", "-n", "vm.swapusage")
    gpu = re.search(
        r'"Device Utilization %"=(\d+)',
        command("/usr/sbin/ioreg", "-r", "-c", "AGXAccelerator", "-d", "1"),
    )
    return {
        "ticks": cpu_ticks(),
        "gpu": int(gpu[1]) if gpu else None,
        "load": round(os.getloadavg()[0], 2),
        "pressure": int(
            command("/usr/sbin/sysctl", "-n", "kern.memorystatus_vm_pressure_level")
        ),
        "swap_gib": round(float(re.search(r"used =\s*([\d.]+)M", swap)[1]) / 1024, 2),
        "compressed_gib": round(
            count("Pages occupied by compressor") * page / 2**30, 2
        ),
        "out_bytes": count("Swapouts") * page,
        "in_bytes": count("Swapins") * page,
    }


def processes(jobs=JOBS):
    pids = {}
    for job in jobs:
        raw = command("/bin/launchctl", "print", DOMAIN + "/local.penelope.v2." + job)
        match = re.search(r"(?m)^\s*pid = (\d+)$", raw)
        if match:
            pids[int(match[1])] = job
    result = {}
    if pids:
        for line in command(
            "/bin/ps", "-p", ",".join(map(str, pids)), "-o", "pid=,pcpu=,rss="
        ).splitlines():
            pid, cpu, rss = line.split()
            if int(pid) in pids:
                result[pids[int(pid)]] = {
                    "pid": int(pid),
                    "cpu": float(cpu),
                    "rss_mib": round(int(rss) / 1024),
                }
    return result


def source():
    if SOURCE.resolve() != SOURCE or not SOURCE.is_file():
        raise ValueError("Base V2 indisponible")
    db = sqlite3.connect(SOURCE.as_uri() + "?mode=ro", uri=True, timeout=2)
    db.execute("pragma query_only=on")
    db.execute("begin")
    return db


def config():
    cfg = tomllib.loads((PROFILE / "config/config.toml").read_text())
    selector = BASE / "models/.text-model"
    model = selector.read_text().strip() if selector.exists() else "unknown"
    active = command("/bin/launchctl", "print", DOMAIN + "/local.penelope.v2.mlx")
    if "penelope-qwen4/runtime/bin/mlx-serve" in active and "state = running" in active:
        model = "qwen4"
    return {
        "local": cfg["models"]["routing"]["hybrid"]["mode"] == "local_only"
        and cfg["providers"]["local"]["base_url"] == "http://127.0.0.1:18282/v1",
        "model": {
            "qwen4": "Qwen4 35B-A3B MLX 32 Go",
            "standard": "Qwen3.5 9B 4 bits",
            "heretic": "Qwen3.5 9B Heretic",
            "small": "Qwen3 1,7B",
        }.get(model, "inconnu"),
    }


def available():
    with socket.socket() as sock:
        sock.settimeout(1)
        mlx = sock.connect_ex(("127.0.0.1", 18282)) == 0
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(1)
        daemon = sock.connect_ex(str(PROFILE / "state/rpc.sock")) == 0
    return {"mlx": mlx, "daemon": daemon}


def queue():
    with closing(source()) as db:
        states = dict(
            db.execute(
                "select state,count(*) from turn_queue where state in ('pending','leased') group by state"
            )
        )
        return {
            "queued": states.get("pending", 0),
            "running": states.get("leased", 0),
            "inflight": db.execute(
                "select count(*) from llm_requests where state in ('planned','dispatching','response_started')"
            ).fetchone()[0],
            "oldest": db.execute(
                """select coalesce(round(max((julianday('now')-julianday(created_at))*86400)),0) from llm_requests where state in ('planned','dispatching','response_started')"""
            ).fetchone()[0],
            "approvals": db.execute(
                "select count(*) from approval_requests where state='pending'"
            ).fetchone()[0],
            "active": db.execute(
                "select count(*) from schedules where state='active'"
            ).fetchone()[0],
            "auth": db.execute(
                "select count(*) from mcp_servers where state='auth_required'"
            ).fetchone()[0],
        }


def morning(now):
    t = dt.datetime.fromtimestamp(now, TZ)
    return 380 <= t.hour * 60 + t.minute < 510


def focused(db, now):
    if morning(now):
        return True
    # Un déclenchement différé en heures calmes ne consomme pas le modèle.
    return bool(
        db.execute(
            """
        select exists(
            select 1 from schedules s where state='active' and kind='cron'
            and (unixepoch(last_run) between ?-610 and ?
              or (unixepoch(next_run) between ?-610 and ?+610
                and not exists (select 1 from kv where k='scheduler.quiet.held.'||s.id and v=s.next_run))))
        or exists(select 1 from turn_queue where state in ('pending','leased')
                  or unixepoch(finished_at) between ?-610 and ?)
        or exists(select 1 from llm_requests where state in ('planned','dispatching','response_started'))
        """,
            (now,) * 6,
        ).fetchone()[0]
    )


IDLE, ACTIVE, CLOSE = range(3)


def sampling_mode(now):
    try:
        with closing(source()) as db:
            active = focused(db, now)
    except Exception:
        active = True  # Signaler une panne même hors créneau.
    with closing(sqlite3.connect(SAMPLES)) as db, db:
        db.execute(
            "create table if not exists checks(ts integer primary key,active integer)"
        )
        previous = db.execute(
            "select active from checks where ts>=? and ts<? order by ts desc limit 1",
            (now - 900, now),
        ).fetchone()
        mode = ACTIVE if active else CLOSE if previous == (ACTIVE,) else IDLE
        db.execute("insert or replace into checks values (?,?)", (now, mode))
        db.execute("delete from checks where ts<?", (now - 14 * 86400,))
    return mode


def pulses(start):
    # Le job launchd rend la main avant la prochaine échéance, même au réveil.
    end = (start // 600 + 1) * 600
    for target in range(start + 30, end - 20, 30):
        if time.time() >= target:
            continue
        time.sleep(max(0, target - time.time()))
        if abs(time.time() - target) > 10:
            break
        try:
            data = hardware()
            mlx = processes(("mlx",)).get("mlx", {})
            data.update(mlx_cpu=mlx.get("cpu"), mlx_rss=mlx.get("rss_mib"))
        except Exception:  # noqa: S112 (absence comptée dans la couverture)
            continue
        with closing(sqlite3.connect(SAMPLES)) as db, db:
            db.execute(
                "insert or replace into pulse values (?,?)",
                (int(time.time()), json.dumps(data)),
            )


def load_points(db, rows, start):
    tables = {
        r[0] for r in db.execute("select name from sqlite_master where type='table'")
    }
    checks = (
        dict(db.execute("select ts,active from checks where ts>=?", (start,)))
        if "checks" in tables
        else {}
    )
    points = {r["time"]: r["machine"] for r in rows if "machine" in r}
    if "pulse" in tables:
        points.update(
            (ts, json.loads(raw))
            for ts, raw in db.execute(
                "select ts,metrics from pulse where ts>=?", (start,)
            )
        )
    for row in rows:
        if row["time"] in points:
            mlx = row.get("services", {}).get("mlx", {})
            points[row["time"]].update(
                mlx_cpu=mlx.get("cpu"), mlx_rss=mlx.get("rss_mib")
            )
    prev = None
    for ts, hw in sorted(points.items()):
        if prev and 0 < ts - prev[0] <= 45:
            hw["short_cpu"] = cpu_pct(prev[1]["ticks"], hw["ticks"])
        prev = ts, hw
    return checks, points


def collect():
    now = int(time.time())
    row = {"time": now, "errors": []}
    for name, fn in [
        ("machine", hardware),
        ("services", processes),
        ("config", config),
        ("queue", queue),
        ("ready", available),
    ]:
        try:
            row[name] = fn()
        except Exception as exc:
            row["errors"].append(name + " " + type(exc).__name__)
    try:
        tg = json.loads((BASE / "telegram/getUpdates.json").read_text())
        row["telegram_ok"] = tg["status"] == 200 and 0 <= now - tg["at"] < 120
    except Exception:
        row["errors"].append("sondage Telegram")
    with closing(sqlite3.connect(SAMPLES)) as db, db:
        db.execute(
            "create table if not exists sample(ts integer primary key,metrics text not null)"
        )
        db.execute(
            "create table if not exists pulse(ts integer primary key,metrics text not null)"
        )
        db.execute("delete from pulse where ts<?", (now - 14 * 86400,))
        prev = db.execute(
            "select metrics from sample order by ts desc limit 1"
        ).fetchone()
        if prev and "machine" in row:
            old = json.loads(prev[0])
            if "machine" in old and 0 < now - old["time"] <= 900:
                a, b = old["machine"], row["machine"]
                b["cpu"] = cpu_pct(a["ticks"], b["ticks"])
                for k in ("in_bytes", "out_bytes"):
                    b["delta_" + k] = max(0, b[k] - a[k])
        prior = json.loads(prev[0]) if prev else {}
        adjacent = prev and 0 < now - prior["time"] <= 900
        if not adjacent:
            prior = {}
        try:
            row["offsets"], row["log"] = logs(prior.get("offsets", {}), now)
        except Exception as exc:
            row["offsets"] = prior.get("offsets", {})
            row["errors"].append("logs " + type(exc).__name__)
        if adjacent:
            try:
                row["window"] = interval(prior["time"], now)
            except Exception as exc:
                row["errors"].append("window " + type(exc).__name__)
        db.execute("insert or replace into sample values (?,?)", (now, json.dumps(row)))
        db.execute("delete from sample where ts<?", (now - 14 * 86400,))
    return row


def local_time(ts):
    return dt.datetime.fromtimestamp(ts, TZ).strftime("%d/%m %H h %M")


def stamp(value):
    return int(dt.datetime.fromisoformat(value).timestamp())


def durations(seconds):
    if not seconds:
        return "aucune mesure"
    ordered = sorted(seconds)
    return f"médiane {statistics.median(ordered):.1f} s, p95 {ordered[math.ceil(0.95 * len(ordered)) - 1]:.1f} s, maximum {ordered[-1]:.1f} s"


# La file peut être acquittée après une interruption de boucle.
TURN_OUTCOMES = """
with observed_turns as (
  select t.*, case when t.state='done' and (
    select json_extract(e.payload,'$.reason') from events e
    where e.kind='turn.finished' and e.session_id=t.session_id
      and json_extract(e.payload,'$.turn_id')=t.id
    order by e.ts desc limit 1
  )='loop_aborted' then 'loop_aborted' else t.state end as outcome
  from turn_queue t
)
"""


def activity(db, start, first):
    cutoff = (
        dt.datetime.fromtimestamp(start, dt.UTC)
        .isoformat(timespec="milliseconds")
        .replace("+00:00", "Z")
    )
    req = list(
        db.execute(
            """select state, (julianday(updated_at)-julianday(created_at))*86400,
              model like 'local:%', instr(lower(coalesce(error,'')),'context')>0,updated_at
              from llm_requests where updated_at>=?""",
            (cutoff,),
        )
    )
    done = [
        max(0, r[1]) for r in req if r[0] == "completed" and r[2] and r[1] is not None
    ]
    failed = sum(r[0] == "failed" and bool(r[2]) for r in req)
    unknown = sum(r[0] == "send_unknown" for r in req)
    other = sum(not r[2] for r in req)
    observed = [
        r
        for r in req
        if stamp(r[4]) >= first and r[2] and r[0] in ("completed", "failed")
    ]
    observed_durations = [
        r[1] for r in observed if r[0] == "completed" and r[1] is not None
    ]
    since_ok = sum(r[0] == "completed" for r in observed)
    context = sum(r[0] == "failed" and r[2] and r[3] for r in req)
    tokens = db.execute(
        """select count(*),coalesce(sum(prompt),0),coalesce(sum(completion),0),
       coalesce(max(prompt),0),coalesce(sum(estimated),0) from usage where ts>=? and model='default_model'""",
        (cutoff,),
    ).fetchone()
    turns = list(
        db.execute(
            TURN_OUTCOMES
            + """select outcome,(julianday(finished_at)-julianday(started_at))*86400,
      (julianday(started_at)-julianday(enqueued_at))*86400,instr(lower(coalesce(last_error,'')),'contexttoolarge')>0
      from observed_turns where finished_at>=?""",
            (cutoff,),
        )
    )
    lines = [
        f"Appels locaux suivis par le daemon · {len(done)} réussis, {failed} en échec, {unknown} d’issue incertaine, {other} hors identifiant local.",
        f"Appels ouverts à la lecture de la base · {sum(r[0] in ('planned', 'dispatching', 'response_started') for r in req)}.",
        f"Échecs mentionnant le contexte · {context}.",
        f"Depuis le premier relevé de cette fenêtre · {since_ok} appels locaux réussis, {len(observed) - since_ok} en échec.",
        "Durée des appels réussis depuis le premier relevé · "
        + durations(observed_durations)
        + ".",
        "Durée des appels réussis sur la fenêtre complète · " + durations(done) + ".",
        f"Usage MLX, traitements de fond inclus · {tokens[0]} lignes, {tokens[1]} jetons en entrée, {tokens[2]} en sortie, pic de {tokens[3]} en entrée. Estimations sur {tokens[4]} lignes.",
        f"Tours terminés · {sum(r[0] == 'done' for r in turns)} clôturés sans arrêt de boucle, {sum(r[0] == 'loop_aborted' for r in turns)} arrêts de boucle, {sum(r[0] == 'failed' for r in turns)} autres échecs, dont {sum(r[3] for r in turns if r[0] == 'failed')} dépassements de contexte.",
        "Durée des tours clôturés sans arrêt de boucle · "
        + durations([r[1] for r in turns if r[0] == "done" and r[1] is not None])
        + ".",
        f"Attente maximale des tours terminés · {max([r[2] for r in turns if r[2] is not None] or [0]):.1f} s.",
    ]
    problems = (
        failed
        + unknown
        + other
        + sum(r[0] in ("failed", "loop_aborted") for r in turns)
    )
    lines.append(
        "Tâches · l’exécution technique ne garantit pas la qualité du résultat."
    )
    cutover = db.execute(
        "select min(ts) from events where kind='schedule.rearmed'"
    ).fetchone()[0]
    for (
        key,
        last,
        failures,
        held,
        nxt,
    ) in db.execute("""select id,last_run,failures_in_a_row,
      exists(select 1 from kv where k='scheduler.quiet.held.'||schedules.id and v=next_run),next_run
      from schedules where state='active' order by next_run"""):
        name = job_label(key)
        results = dict(
            db.execute(
                TURN_OUTCOMES
                + """select outcome,count(*) from observed_turns where (finished_at>=? or state in ('leased','pending'))
           and json_extract(payload,'$.schedule')=? group by outcome""",
                (cutoff, key),
            )
        )
        fired = db.execute(
            """select count(*) from events where kind='schedule.fired' and ts>=?
            and json_extract(payload,'$.schedule')=?""",
            (cutoff, key),
        ).fetchone()[0]
        errors = db.execute(
            """select count(*) from events where kind='schedule.failed' and ts>=?
           and json_extract(payload,'$.schedule')=?""",
            (cutoff, key),
        ).fetchone()[0]
        problems += max(errors, failures)
        info = []
        if held:
            info.append("heures calmes")
        if last and last >= cutoff and (not cutover or last >= cutover):
            info.append("dernier passage " + local_time(stamp(last)))
        if fired:
            info.append(f"déclenchements {fired}")
        if errors or failures:
            info.append(
                f"événements schedule.failed {errors}, série d’échecs en cours {failures}"
            )
        for state, text in [
            ("done", "terminés"),
            ("loop_aborted", "arrêts de boucle"),
            ("failed", "échoués"),
            ("leased", "en cours"),
            ("pending", "en attente"),
        ]:
            if results.get(state):
                info.append(f"{text} {results[state]}")
        if not held and nxt and stamp(nxt) < time.time() - 600:
            info.append("échéance dépassée de plus de 10 min")
            problems += 1
        if info:
            lines.append(name + " · " + ", ".join(info) + ".")
    return lines, problems, since_ok


def logs(prev, now):
    # Même source que stderr du daemon. Un seul comptage, sans copier les messages.
    counts = {
        "warnings": 0,
        "model_errors": 0,
        "backup_errors": 0,
        "errors": 0,
        "malformed": 0,
        "mlx_trace": 0,
        "mlx_oom": 0,
        "rotations": 0,
    }
    offsets = {}
    for path in [
        BASE / "logs/mlx.log",
        *sorted((PROFILE / "logs").glob("penelope-*.jsonl"))[-2:],
    ]:
        if path.is_symlink() or not path.is_file():
            raise ValueError("Journal")
        with path.open("rb") as stream:
            st = os.fstat(stream.fileno())
            old = prev.get(path.name)
            pos = 0
            if old and old[0] == st.st_ino and old[1] <= st.st_size:
                pos = old[1]
            elif not prev:
                pos = st.st_size
            elif old:
                counts["rotations"] += 1
            stream.seek(pos)
            while True:
                line = stream.readline()
                if not line.endswith(b"\n"):
                    break
                pos += len(line)
                if path.suffix == ".jsonl":
                    try:
                        record = json.loads(line)
                        level = record.get("level")
                        target = str(record.get("target", ""))
                        if level == "ERROR":
                            counts["model_errors"] += int(
                                target.startswith(
                                    ("penelope_llm", "penelope_app::inference")
                                )
                            )
                            counts["backup_errors"] += int(
                                target.startswith("penelope_ops::backup")
                            )
                    except (ValueError, AttributeError):
                        counts["malformed"] += 1
                        continue
                    counts["errors"] += int(level == "ERROR")
                    counts["warnings"] += int(level == "WARN")
                else:
                    counts["mlx_trace"] += int(
                        line.startswith(b"Traceback (most recent call last)")
                    )
                    counts["mlx_oom"] += int(
                        bool(
                            re.search(
                                rb"out of memory|memoryerror|insufficient memory",
                                line,
                                re.IGNORECASE,
                            )
                        )
                    )
            offsets[path.name] = [st.st_ino, pos]
    if len(offsets) < 2:
        raise ValueError("Journaux incomplets")
    return offsets, counts


def interval(start, end):
    begin = (
        dt.datetime.fromtimestamp(start, dt.UTC)
        .isoformat(timespec="milliseconds")
        .replace("+00:00", "Z")
    )
    limit = (
        dt.datetime.fromtimestamp(end, dt.UTC)
        .isoformat(timespec="milliseconds")
        .replace("+00:00", "Z")
    )
    with closing(source()) as db:
        r = db.execute(
            """select count(*) filter(where state='completed'), count(*) filter(where state='failed'),
            round(max((julianday(updated_at)-julianday(created_at))*86400) filter(where state='completed'),1)
            from llm_requests where updated_at>=? and updated_at<? and model like 'local:%'""",
            (begin, limit),
        ).fetchone()
        return {"ok": r[0], "failed": r[1], "max_s": r[2]}


def job_label(schedule_id):
    # Identifiant stable sur cette installation, sans exposer le libellé de la tâche.
    return "Tâche " + hashlib.sha256(schedule_id.encode()).hexdigest()[:8]


def epoch(iso):
    return dt.datetime.fromisoformat(iso).timestamp()


def peak(points, key, fallback="n.d."):
    return max((p[key] for p in points if p.get(key) is not None), default=fallback)


def swap_transfer(ts_points):
    pairs = [
        (p, q)
        for (a, p), (b, q) in itertools.pairwise(ts_points)
        if 0 < b - a <= 45
        and all(0 <= p.get(k, -1) <= q.get(k, -1) for k in ("in_bytes", "out_bytes"))
    ]
    if not pairs:
        return "Swap non mesuré sur ce tour."
    read, write = (
        sum(q[k] - p[k] for p, q in pairs) / 2**20 for k in ("in_bytes", "out_bytes")
    )
    return f"Swap système entre points du tour · {read:.1f} Mio lus, {write:.1f} Mio écrits sur {len(pairs)} intervalles courts."


def job_details(db, start, now, points):
    cutoff = (
        dt.datetime.fromtimestamp(start, dt.UTC)
        .isoformat(timespec="milliseconds")
        .replace("+00:00", "Z")
    )
    jobs = db.execute(
        TURN_OUTCOMES
        + """
        select t.id,t.session_id,t.outcome,t.enqueued_at,t.started_at,t.finished_at,t.attempts,
               json_extract(t.payload,'$.schedule')
        from observed_turns t
        where (t.finished_at>=? or t.state in ('leased','pending'))
        and (json_extract(t.payload,'$.schedule') is not null or t.kind='message') order by t.enqueued_at
    """,
        (cutoff,),
    )
    out = []
    for key, sid, state, enq, begin, finish, attempts, scheduled in jobs:
        a = epoch(enq)
        if not scheduled and not morning(a):
            continue
        name = job_label(scheduled) if scheduled else "Message hors planification"
        b = epoch(begin) if begin else None
        end = epoch(finish) if finish else now
        status = {
            "leased": "en cours",
            "pending": "en attente",
            "done": "terminé",
            "loop_aborted": "échec par arrêt de boucle",
            "failed": "échec",
        }.get(state, "autre état")
        line = f"{local_time(a)} · {name} · {status} · {attempts} tentative(s)"
        if not begin:
            out.append(f"{line} · attente {max(0, end - a):.1f} s.")
            continue
        out.append(
            f"{line} · attente {max(0, b - a):.1f} s · exécution {max(0, end - b):.1f} s."
        )
        # Une requête de fond peut partager la session. Exiger le lien explicite au tour.
        requests = db.execute(
            """
            select (julianday(l.updated_at)-julianday(l.created_at))*86400
            from llm_requests l where l.session_id=? and l.model like 'local:%'
            and l.state='completed' and l.created_at>=? and (? is null or l.created_at<=?)
            and exists (select 1 from usage u where u.session_id=l.session_id
                and u.turn_id=? and u.request_hash=l.request_hash) order by l.created_at
        """,
            (sid, begin, finish, finish, key),
        )
        times = [r[0] for r in requests if r[0] is not None]
        calls, elapsed, largest = len(times), sum(times), max(times, default=0)
        first_call = f"{times[0]:.1f} s" if times else "n.d."
        total, prompts, completion, estimates = db.execute(
            """
            select count(*),sum(prompt),sum(completion),sum(estimated)
            from usage where session_id=? and turn_id=? and model='default_model'
        """,
            (sid, key),
        ).fetchone()
        out.append(
            f"Appels locaux réussis rattachés · {calls}/{total} lignes d’usage · premier {first_call} · cumul {elapsed or 0:.1f} s · max {largest or 0:.1f} s · {prompts or 0} jetons en entrée, {completion or 0} en sortie, {estimates or 0} estimations."
        )
        # Les outils ne portent pas de turn_id. Exclure les sessions ambiguës.
        limit = finish or dt.datetime.fromtimestamp(now, dt.UTC).isoformat(
            timespec="milliseconds"
        ).replace("+00:00", "Z")
        tools, ms, failures, rejected = db.execute(
            """
            select count(*) filter(where e.kind='runtime.tool'),
                   sum(json_extract(e.payload,'$.duration_ms')) filter(where e.kind='runtime.tool'),
                   count(*) filter(where e.kind='runtime.tool' and json_extract(e.payload,'$.ok')=0),
                   count(*) filter(where e.kind='conv.tool_result' and json_extract(e.payload,'$.ok')=0)
            from events e where e.kind in ('runtime.tool','conv.tool_result') and e.session_id=? and e.ts between ? and ?
            and not exists(select 1 from turn_queue t where t.session_id=e.session_id and t.id!=?
               and t.started_at<=e.ts and (t.finished_at is null or t.finished_at>=e.ts))
        """,
            (sid, begin, limit, key),
        ).fetchone()
        if rejected:
            out.append(
                f"Résultats d’outils négatifs · {rejected}, refus et appels non exécutés inclus. Ce décompte peut recouper les erreurs chronométrées."
            )
        sample_times = sorted((ts, p) for ts, p in points.items() if b <= ts <= end)
        hits = [p for _, p in sample_times]
        out.append(
            f"Outils chronométrés · {tools}, dont {failures or 0} en échec · cumul {(ms or 0) / 1000:.3f} s. Machine pendant ce tour · {len(hits)} points, GPU max {peak(hits, 'gpu')} %, RSS MLX max {peak(hits, 'mlx_rss')} Mio, pression en alerte {sum(p['pressure'] >= 2 for p in hits)}/{len(hits)}."
            if hits
            else f"Outils chronométrés · {tools}, dont {failures or 0} en échec · cumul {(ms or 0) / 1000:.3f} s. Aucun point matériel pendant ce tour."
        )
        if hits:
            out.append(swap_transfer(sample_times))
    return out or ["Aucun tour planifié ou message du créneau matinal observé."]


def report(hours):
    now = int(time.time())
    start = now - int(hours * 3600)
    with closing(sqlite3.connect(SAMPLES.as_uri() + "?mode=ro", uri=True)) as db:
        rows = [
            json.loads(r[0])
            for r in db.execute(
                "select metrics from sample where ts>=? order by ts", (start,)
            )
        ]
        checks, points = load_points(db, rows, start)
    if not rows:
        raise ValueError("Aucun relevé sur la période")
    last = rows[-1]

    def vals(group, key):
        return [
            row[group][key] for row in rows if row.get(group, {}).get(key) is not None
        ]

    def span(group, key):
        data = vals(group, key)
        if not data:
            return "n.d."
        return f"{statistics.mean(data):.1f} / {max(data):.1f}"

    warnings = []
    times = sorted(set(checks).union(r["time"] for r in rows))
    missed = sum(
        active and not any(abs(r["time"] - ts) < 60 for r in rows)
        for ts, active in checks.items()
    )
    idle = sum(not active for active in checks.values())
    gaps = [b - a for a, b in itertools.pairwise(times) if b - a > 900]
    missing = sum(bool(r["errors"]) for r in rows)
    stale = now - times[-1] > 900
    if missed or missing or stale or gaps or times[0] - start > 900:
        warnings.append("couverture matérielle partielle")
    starts = [row["time"] for row in rows]
    failures = {
        job: sum(job not in r["services"] for r in rows if "services" in r)
        for job in JOBS
    }
    restarts = {
        job: sum(x != y for x, y in itertools.pairwise(pids))
        for job in JOBS
        if (
            pids := [
                r["services"][job]["pid"] for r in rows if job in r.get("services", {})
            ]
        )
    }
    if any(failures.values()):
        warnings.append("service absent au prélèvement")
    if any(restarts.values()):
        warnings.append("changement de PID")
    tg = sum(r.get("telegram_ok") is False for r in rows)
    if tg:
        warnings.append("sondage Telegram")
    if not all(vals("config", "local")) or not vals("config", "local"):
        warnings.append("routage à vérifier")
    pressure = vals("machine", "pressure")
    if any(p["pressure"] >= 2 for p in points.values()):
        warnings.append("pression mémoire")
    unavailable = {
        job: sum(v is False for v in vals("ready", job)) for job in ("mlx", "daemon")
    }
    if any(unavailable.values()):
        warnings.append("socket indisponible")
    if any(t > 600 for t in vals("queue", "oldest")):
        warnings.append("appel ouvert depuis plus de 10 min")
    if any(vals("queue", "auth")):
        warnings.append("authentification MCP")
    try:
        with closing(source()) as db:
            lines, bad, done = activity(db, start, starts[0])
        if bad:
            warnings.append("erreurs ou écarts d’exécution")
    except Exception as exc:
        lines = ["Base V2 non lisible · " + type(exc).__name__]
        warnings.append("mesure des inférences indisponible")
        done = 0
    try:
        with closing(source()) as db:
            details = job_details(db, start, time.time(), points)
    except Exception as exc:
        details = ["Détail indisponible · " + type(exc).__name__]
        warnings.append("chronométrage des tâches indisponible")
    fine = list(points.values())
    actual = set(points).difference(starts)
    targets = [
        target
        for ts, active in checks.items()
        if active == ACTIVE
        for target in range(ts + 30, (ts // 600 + 1) * 600 - 20, 30)
        if target <= now
    ]
    observed = sum(any(target + i in actual for i in range(15)) for target in targets)
    expected = sum(
        target <= now - 15 or any(target + i in actual for i in range(15))
        for target in targets
    )
    if observed < expected:
        warnings.append("échantillonnage à 30 s partiel")
    log = {
        k: sum(vals("log", k))
        for k in [
            "errors",
            "warnings",
            "model_errors",
            "backup_errors",
            "mlx_oom",
            "mlx_trace",
            "rotations",
            "malformed",
        ]
    }
    if log["errors"] or log["mlx_trace"] or log["mlx_oom"]:
        warnings.append("erreurs des journaux")
    if log["rotations"] or log["malformed"]:
        warnings.append("journaux partiels")
    verdict = (
        "À examiner · " + ", ".join(warnings)
        if warnings
        else (
            "Aucun incident détecté dans les mesures disponibles"
            if done
            else "Aucun appel local terminé à évaluer"
        )
    )

    def summary(d):
        return ", ".join(f"{job} {n}" for job, n in d.items() if n) or "aucun"

    first = starts[0]
    deltas = vals("machine", "delta_out_bytes")
    script_swap = (
        f"Swap entre prélèvements rapprochés · {sum(vals('machine', 'delta_in_bytes')) / 2**20:.1f} Mio lus, {sum(deltas) / 2**20:.1f} Mio écrits."
        if deltas
        else "Activité du swap non mesurée sur cet intervalle."
    )
    result = [
        "# Pénélope V2 · Mac",
        "",
        f"**{verdict}**",
        "",
        f"Fenêtre des traitements du {local_time(start)} au {local_time(now)}, heure locale du Mac.",
        f"Matériel et services · nombre de relevés {len(rows)}, de {local_time(first)} à {local_time(starts[-1])}, {missing} partiels, {missed} manqués, {idle} contrôles hors activité, {len(gaps)} interruptions de plus de 15 min. Dernier contrôle {local_time(times[-1])}.",
        "Les statistiques des traitements antérieurs au premier relevé viennent de la base V2. Elles peuvent concerner une configuration précédente.",
        "Modèle sélectionné · " + ", ".join(sorted(set(vals("config", "model")))) + ".",
        f"Routage local configuré sur {sum(vals('config', 'local'))}/{len(rows)} relevés.",
        "",
        "## Inférence et exécution",
        "",
        *lines,
        "",
        "## Tours planifiés et messages du créneau matinal",
        *details,
        "Seuls les appels reliés au tour via l’usage sont chronométrés ici. Les durées cumulées peuvent se chevaucher. Les événements d’outils sont filtrés par session et période sans tour concurrent dans la même session.",
        "## Machine et services",
        f"Créneau prioritaire 06 h 20 à 08 h 30, puis selon activité. Points supplémentaires à 30 s · {observed} sur {expected} attendus à cet instant. CPU système max sur intervalles courts {peak(fine, 'short_cpu')} %, GPU max {peak(fine, 'gpu')} %, pression en alerte {sum(p['pressure'] >= 2 for p in fine)}/{len(fine)}.",
        "",
        "Relevés à dix minutes, moyenne / maximum · CPU système entre relevés "
        + span("machine", "cpu")
        + " %, GPU système instantané "
        + span("machine", "gpu")
        + " %, charge à une minute "
        + span("machine", "load")
        + ".",
        f"Mémoire comprimée {span('machine', 'compressed_gib')} Gio, swap utilisé {span('machine', 'swap_gib')} Gio. Pression en alerte sur {sum(p >= 2 for p in pressure)}/{len(pressure)} mesures dont {sum(p >= 4 for p in pressure)} critiques.",
        script_swap,
        f"Planifications actives au dernier relevé · {last.get('queue', {}).get('active', 'n.d.')}. Connecteurs en attente d’autorisation · {last.get('queue', {}).get('auth', 'n.d.')}.",
        f"File maximale observée · {max(vals('queue', 'queued'), default='n.d.')} tours en attente. Approbations au dernier relevé · {last.get('queue', {}).get('approvals', 'n.d.')}.",
        f"Services injoignables · {summary(unavailable)}. Appels en cours au dernier relevé · {last.get('queue', {}).get('inflight', 'n.d.')}.",
        f"Prélèvements sans processus · {summary(failures)}. Changements de PID · {summary(restarts)}. Sondages Telegram en anomalie · {tg}.",
        f"Journaux lus entre les relevés · {log['warnings']} avertissements, {log['errors']} erreurs du daemon (inférence {log['model_errors']}, sauvegarde {log['backup_errors']}), {log['mlx_trace']} traces d’exception MLX, {log['mlx_oom']} mentions de mémoire insuffisante, {log['rotations']} rotations, {log['malformed']} lignes illisibles.",
        "",
        "## Détail des relevés à 10 minutes d’intervalle",
        "",
        "| Début | CPU moy. % | CPU max % | GPU max % | Pression max | Swap max Gio | Swap lu/écrit Mio | MLX CPU max % | MLX RSS max Mio | File initiale | Appels OK / KO | Max s | Points | Erreurs daemon |",
        "|---|---:|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    ordered = sorted(points.items())
    pos = 0
    for i, row in enumerate(rows):
        following = rows[i + 1] if i + 1 < len(rows) else {}
        part = following.get("window", {})
        hw = following.get("machine", {}) if part else {}
        stop = min(following.get("time", now + 1), row["time"] + 900)
        window_points = []
        while pos < len(ordered) and ordered[pos][0] < stop:
            if ordered[pos][0] >= row["time"]:
                window_points.append(ordered[pos][1])
            pos += 1
        swap = None
        if "delta_in_bytes" in hw:
            swap = f"{hw['delta_in_bytes'] / 2**20:.1f}/{hw['delta_out_bytes'] / 2**20:.1f}"
        fields = [
            local_time(row["time"]),
            hw.get("cpu"),
            peak(window_points, "short_cpu"),
            peak(window_points, "gpu"),
            {1: "normale", 2: "alerte", 4: "critique"}.get(
                peak(window_points, "pressure")
            ),
            peak(window_points, "swap_gib"),
            swap,
            peak(window_points, "mlx_cpu"),
            peak(window_points, "mlx_rss"),
            row.get("queue", {}).get("queued"),
            f"{part['ok']} / {part['failed']}" if part else None,
            part.get("max_s"),
            len(window_points),
            following.get("log", {}).get("errors") if part else None,
        ]
        result.append(
            "| "
            + " | ".join(str(x) if x is not None else "n.d." for x in fields)
            + " |"
        )
    result += [
        "",
        "Chaque ligne commence à l’heure indiquée. Le CPU moyen, le swap transféré, les appels et les erreurs sont renseignés à la clôture de l’intervalle au relevé suivant si contigu. Les maxima matériels incluent les points déjà disponibles sur la tranche en cours. Journaux hors créneaux exclus. CPU MLX exprimé par cœur. Le RSS exclut une partie des allocations GPU. Les pics entre mesures peuvent passer inaperçus. Les durées incluent le traitement du contexte. Aucun test de génération artificiel.",
    ]
    table = next(i for i, v in enumerate(result) if v.startswith("| Début"))
    return (
        "\n\n".join(filter(None, result[:table]))
        + "\n\n"
        + "\n".join(result[table:])
        + "\n"
    )


def save_report():
    tmp = HERE / ".report.tmp"
    tmp.write_text(report(24))
    tmp.replace(HERE / "rapport.md")


if __name__ == "__main__":
    if (
        HERE != HOME / ".local/penelope-v2-monitor"
        or HERE.stat().st_mode & 0o077
        or HERE.stat().st_uid != os.getuid()
    ):
        raise SystemExit("Dossier privé requis")
    if sys.argv[1:] == ["sample"]:
        mode = sampling_mode(int(time.time()))
        if mode == IDLE:
            raise SystemExit(0)
        result = collect()
        save_report()
        if mode == ACTIVE:
            pulses(result["time"])
        if result["errors"]:
            raise SystemExit(2)
    elif sys.argv[1:2] == ["report"]:
        hours = float(sys.argv[2]) if len(sys.argv) > 2 else 24
        if not 0 < hours <= 336:
            raise ValueError("Période")
        print(report(hours), end="")
    else:
        raise SystemExit(1)
