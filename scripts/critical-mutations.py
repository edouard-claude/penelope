"""Mutations locales isolées sur HEAD. Aucun journal brut exporté."""
import json
import os
import pathlib
import re
import subprocess
import tempfile
import time

MUTATIONS = [
    ("kernel", "effects", "AND attempts=?6", "AND attempts>=?6", "old_attempt_cannot_complete_a_recovered_dispatch"),
    ("kernel", "turn", "SET state='pending' WHERE state='leased'",
     "SET state='done' WHERE state='leased'", "recover_on_boot_releases_everything"),
    ("hitl", "lib", "AND state='pending' AND expires_at>?6",
     "AND state!='expired' AND expires_at>?6", "ca_9_1_first_decision_wins"),
    ("hitl", "lib", "AND expires_at>?6", "AND expires_at>=?6", "expiry"),
]


def check(root, crate, name):
    command = ["cargo", "test", "--offline", "--locked", "-p", "penelope-"+crate, "--lib", name]
    start = time.monotonic()
    proc = subprocess.run(command, cwd=root, capture_output=True, text=True, timeout=600)
    matches = re.findall(r"^test ([\w:]+) \.\.\. (ok|FAILED)$", proc.stdout, re.M)
    failures = [test for test, status in matches if status == "FAILED"]
    if not matches or proc.returncode != (101 if failures else 0) or "test result:" not in proc.stdout:
        raise RuntimeError("Exécution invalide, vérifier " + " ".join(command))
    return dict(command=command, count=len(matches), failures=failures,
                seconds=round(time.monotonic()-start, 3))


def run(root):
    rev = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    with tempfile.TemporaryFile() as archive:
        subprocess.run(["git", "archive", rev], stdout=archive, check=True)
        archive.seek(0)
        subprocess.run(["tar", "-xf", "-", "-C", root], stdin=archive, check=True)
    os.environ["CARGO_TARGET_DIR"] = str(root / "target")
    survived = False
    for crate, module, old, new, test in MUTATIONS:
        path = root / "crates" / ("penelope-"+crate) / "src" / (module+".rs")
        clean = path.read_text()
        if clean.count(old) != 1:
            raise ValueError(old)
        baseline = check(root, crate, test)
        if baseline["failures"]:
            raise RuntimeError(baseline)
        path.write_text(clean.replace(old, new))
        trial = check(root, crate, test)
        path.write_text(clean)
        survived |= not trial["failures"]
        print(json.dumps(dict(revision=rev, mutation=new, baseline=baseline, trial=trial)), flush=True)
    return int(survived)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        raise SystemExit(run(pathlib.Path(tmp)))
