"""Projection en lecture seule du moteur. Aucune commande n’est lue depuis le journal."""
import contextlib
import fcntl
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import time
import uuid

os.umask(0o077)
base = Path.home() / "Library/Application Support/PenelopeSync"
flows = base.parent / "Penelope/workflows"
scope = "ui-runtime-v1"


def cli(*args):
    out = subprocess.run([base / "penelope", "--json", "--timeout", "12", *args],
                         capture_output=True, timeout=18, check=True)
    return json.loads(out.stdout)


def publish(value):
    # Le CLI local signe la note sur le Mac. La surface distante refuse ce fil.
    subprocess.run([base / "mac.sh", "note", "--session", scope, "--id",
                    "ui-" + uuid.uuid4().hex, "snapshot", value],
                   capture_output=True, check=True, timeout=20)


def schedules():
    return [r for r in cli("schedule","list") if isinstance(r.get("target"),dict)
            and r["target"].get("workflowId","").startswith("ui-")]


def resumed_chats():
    # Une reprise après approbation n'a plus de claim dans JetStream.
    # Ne projeter que les identifiants publics des fils déjà associés.
    db = base.parent / "Penelope/penelope.db"
    if not db.is_file():
        return []
    with contextlib.closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True, timeout=0.3)) as conn:
        active = {row[0] for row in conn.execute(
            "SELECT session_id FROM turn_queue WHERE state='leased' AND kind='resume'")}
    if not active:
        return []
    return sorted(path.name for path in base.glob("ui-*")
                  if re.fullmatch(r"ui-(?:main|[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})", path.name)
                  and not path.is_symlink() and path.is_file() and path.stat().st_size <= 128
                  and path.read_text().strip() in active)[:8]


def snapshot():
    def definition(wid):
        if not re.fullmatch("ui-[a-f0-9]{16}",wid):
            return {}
        path = flows / (wid+".workflow.json")
        return json.loads(path.read_text()) if path.is_file() else {}
    rows = []
    for run in cli("wf","runs"):
        flow = definition(run["workflow_id"])
        if not flow:
            continue
        step = next((s for s in flow["steps"] if s["id"] == run["current_step"]),{})
        rows.append(dict(name=flow["metadata"]["name"][:70],id=run["id"],step=run["current_step"],
                         label=step.get("name","")[:70],state=run["state"],visit=run["iterations"],
                         choices=step.get("choices",[])))
    rules = [dict(name=definition(r["target"]["workflowId"]).get("metadata",{}).get("name","Workflow")[:70],
                  id=r["id"],active=r.get("state")=="active",expr=r.get("spec",{}).get("expr","")) for r in schedules()]
    state = {"runs":rows[:6],"rules":rules[:6]}
    try:
        resumed = resumed_chats()
        if resumed:
            state["resumed"] = resumed
            state["observed"] = int(time.time()) // 60 * 60
    except (OSError, sqlite3.Error, UnicodeError):
        pass  # Ne pas bloquer les workflows si la base locale est indisponible.
    return state


def tick(previous=None):
    state = snapshot()
    while len(json.dumps(state, ensure_ascii=False).encode()) > 4000:
        (state["runs"] or state["rules"]).pop()
    value = json.dumps(state, ensure_ascii=False, separators=(",", ":"))
    if value != previous:
        publish(value)
    return value


if __name__ == "__main__":
    with (base / "runtime.lock").open("a") as lock:
        fcntl.flock(lock,fcntl.LOCK_EX | fcntl.LOCK_NB)
        previous = None
        while True:
            try:
                previous = tick(previous)
            except Exception as exc:
                print(time.ctime(),type(exc).__name__,flush=True)
            time.sleep(5)
