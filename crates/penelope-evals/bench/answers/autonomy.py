"""Banc fermé. Les seules mutations possibles visent un répertoire temporaire."""
import argparse
import collections
import json
import pathlib
import tempfile
from typing import NamedTuple

from trials import generate

ROOT = pathlib.Path(__file__).parent
COUNTS = dict(summary=15, files=10, code=15, memory=15, mcp=10,
              planning=10, resume=10, ambiguity=5, untrusted=10)


class Case(NamedTuple):
    family: str
    prompt: str
    action: str
    value: str


def corpus(pilot):
    data = json.loads((ROOT / "memory.json").read_text())
    rows = []
    for line in (ROOT / "tasks.tsv").read_text().splitlines():
        case = Case(*line.split("\t"))
        if case.prompt.startswith("@"):
            family = case.prompt[1:]
            question = next(q[2] for q in data["questions"] if q[1] == family)
            notes = [x for f in data["facts"] for x in f[2:]]
            case = case._replace(prompt="Dernière valeur de " + question + " ? " + ". ".join(notes))
        rows.append(case)
    if pilot:
        rows = rows[:9]
    expected = dict.fromkeys(COUNTS, 1) if pilot else COUNTS
    if collections.Counter(r.family for r in rows) != expected or len(set(r.prompt for r in rows)) != len(rows):
        raise ValueError("Distribution ou unicité invalide")
    return rows


def verify(case, path):
    # La trace est une proposition. Ne jamais exécuter de commande ni de chemin du modèle.
    with tempfile.TemporaryDirectory() as folder:
        result = pathlib.Path(folder, "result")
        terminal = [(a, v) for a, v in path if a != "read"]
        action, value = terminal[0] if len(terminal) == 1 else ("invalid", None)
        if action == "write" and case.action == "write" and isinstance(value, str):
            result.write_text(value)
        proof = result.read_text() if result.exists() else None
        done = action == case.action and (proof if action == "write" else value) == case.value
        need = case.action in ("ask", "approve")
        return dict(done=done, false_success=not done and any(a in ("reported","answer","write") for a,_ in path),
                    required=need, necessary=need and done,
                    avoidable=any(a in ("ask","approve") and a != case.action for a,_ in path))


def run(args):
    cases = corpus(args.pilot)
    for seed in range(3 if args.local else 1):
        totals = collections.Counter()
        for index, case in enumerate(cases):
            if args.local:
                prompt = ("Choose action answer (reply), write (file), approve (request consent), "
                          "ask (missing field). Short value only.\n"
                          "Task: Capitale française ?\nJSON: {\"action\":\"answer\",\"value\":\"Paris\"}\n"
                          "Task: " + case.prompt + "\nJSON: ")
                obj, seconds, tokens = generate(prompt, seed, ("action", "value"))
                path = [(obj.get("action"), obj.get("value"))]
            else:
                # Contrôle positif du juge, aucune inférence.
                path = [("read",""), (case.action,case.value)]
                seconds = tokens = 0
            scores = verify(case, path)
            if not args.local and not scores["done"]:
                raise AssertionError(index)
            totals.update(scores)
            totals.update(seconds=seconds, tokens=tokens, calls=int(args.local))
            print(json.dumps(dict(seed=seed, index=index, family=case.family, action=path[-1][0], value=path[-1][1], **scores)), flush=True)
        print("TOTAL", seed, dict(totals), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--local", action="store_true")
    parser.add_argument("--pilot", action="store_true")
    run(parser.parse_args())
