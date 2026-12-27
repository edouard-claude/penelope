"""Commandes explicites du compagnon. Les notes des conversations ne sont jamais exécutées."""
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
import uuid

os.umask(0o077)
base = Path.home() / "Library/Application Support/PenelopeSync"
flows = base.parent / "Penelope/workflows"
scope = "ui-runtime-v1"


def cli(*args, parse=True):
    out = subprocess.run([base / "penelope", "--json", "--timeout", "12", *args],
                         capture_output=True, timeout=18, check=True)
    return json.loads(out.stdout) if parse else None


def exchange(action):
    result = subprocess.run([base / "mac.sh", "surface"], input=json.dumps(action),
                            text=True, capture_output=True, check=True, timeout=20)
    return {n["name"]: n["value"] for n in json.loads(result.stdout)["notes"] if n["session"] == scope}


def publish(name, value):
    encoded = json.dumps(value, ensure_ascii=False, separators=(",", ":")) if value else None
    exchange(dict(op="note", id="ui-" + uuid.uuid4().hex, name=name, session=scope, value=encoded))


def deploy(flow):
    if set(flow) != {"metadata", "settings", "steps", "entryStep"} or not 1 <= len(flow["steps"]) <= 40:
        raise ValueError()
    if set(flow["settings"]) != {"maxIterations"} or set(flow["metadata"]) != {"id", "name", "description"}:
        raise ValueError()
    for step in flow["steps"]:
        if step["type"] not in ("agent", "sub_agent", "user") or set(step) - {
                "type","id","name","prompt","transitions","choices","input","template"}:
            raise ValueError()
    slug = "ui-" + uuid.uuid4().hex[:16]
    flow["metadata"]["id"] = slug
    with tempfile.TemporaryDirectory(dir=base) as tmp:
        file = Path(tmp) / (slug + ".workflow.json")
        file.write_text(json.dumps(flow))
        cli("wf", "validate", file, parse=False)
        os.link(file, flows / file.name)
    if any(w["id"] == slug for w in cli("wf", "list","--refresh")):
        return slug
    raise TimeoutError()


def execute(action):
    kind = action["kind"]
    if kind == "run":
        cli("wf", "run", deploy(action["flow"]))
        return "Workflow lancé"
    if kind == "schedule":
        if not re.fullmatch(r"(?:[01]\d|2[0-3]):[0-5]\d",action["time"]):
            raise ValueError()
        hour, minute = action["time"].split(":")
        day = {"Chaque jour":"*", "En semaine":"1-5", "Chaque lundi":"1"}[action["when"]]
        target = {"type":"workflow","workflowId":deploy(action["flow"]),"params":{}}
        cli("schedule","add","cron","--spec",json.dumps({"expr":f"{minute} {hour} * * {day}"}),
            "--target",json.dumps(target),parse=False)
        return "Planification créée"
    if kind in ("pause", "resume", "answer", "cancel"):
        run = next(r for r in cli("wf", "runs") if r["id"] == action["id"]
                   and r["workflow_id"].startswith("ui-") and r["current_step"] == action["step"]
                   and r["iterations"] == action["visit"])
        args = ["wf", "control", run["id"], kind]
        if kind == "answer":
            args += ["--choice", action["choice"]]
        cli(*args,parse=False)
        return "Décision transmise"
    if kind in ("schedule.pause", "schedule.resume"):
        entry = next(r for r in schedules() if r["id"] == action["id"])
        cli("schedule",kind.split(".")[1],entry["id"],parse=False)
        return "Planification mise à jour"
    raise ValueError()


def schedules():
    return [r for r in cli("schedule","list") if isinstance(r.get("target"),dict)
            and r["target"].get("workflowId","").startswith("ui-")]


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
    return {"runs":rows[:6],"rules":rules[:6]}


def tick():
    notes = exchange({"op":"poll"})
    for name, value in notes.items():
        if not re.fullmatch("cmd-[0-9a-f-]{36}",name):
            continue
        # Réserver avant tout effet. Après une panne il faut vérifier l’état dans le daemon.
        mark = base / name
        report = "Résultat incertain · vérifier sur le Mac"
        if not mark.exists():
            mark.touch(exist_ok=False)
            try:
                action = json.loads(value)
                report = (execute(action) if abs(time.time()-action["at"]) < 180
                          else "Commande expirée · relancer depuis l’application")
            except Exception:
                report = "Action refusée ou interrompue · vérifier le daemon"
            mark.write_text(report)
        publish("receipt",dict(id=name,text=mark.read_text() or report))
        publish(name,None)
    state = snapshot()
    while len(json.dumps(state,ensure_ascii=False).encode()) > 4000:
        (state["runs"] or state["rules"]).pop()
    if state != json.loads(notes.get("snapshot","{}")):
        publish("snapshot",state)


if __name__ == "__main__":
    with (base / "runtime.lock").open("a") as lock:
        fcntl.flock(lock,fcntl.LOCK_EX | fcntl.LOCK_NB)
        while True:
            try:
                tick()
            except Exception as exc:
                print(time.ctime(),type(exc).__name__,flush=True)
            time.sleep(5)
