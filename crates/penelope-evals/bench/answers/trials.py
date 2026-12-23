"""Évaluer les blocs synthétiques produits par memory_answer. Aucun accès au vault."""
import argparse
import json
import sys
import time
import urllib.request
from collections import defaultdict

MODEL = "qwen2:0.5b"


def generate(prompt, seed, keys=("answer", "source")):
    schema = dict(type="object", additionalProperties=False, required=keys,
                  properties={k: {"type": ["string", "null"]} for k in keys})
    payload = dict(model=MODEL, prompt=prompt, stream=False, format=schema,
                   options=dict(num_predict=80, num_ctx=2048, temperature=0.2, seed=seed))
    start = time.monotonic()
    # Pas de proxy ni de redirection vers un fournisseur externe.
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    with client.open("http://127.0.0.1:17423/api/generate",
                     json.dumps(payload).encode(), timeout=45) as response:
        record = json.load(response)
    try:
        reply = json.loads(record["response"])
    except json.JSONDecodeError:
        reply = None
    return (reply if isinstance(reply, dict) else {}, time.monotonic() - start,
            record.get("prompt_eval_count", 0) + record.get("eval_count", 0))


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def grade(row, reply):
    expected = row["source"]
    valid = set(reply) == {"answer", "source"}
    citation = valid and expected is not None and reply["source"] == expected and expected in row["evidence"]
    abstained = valid and reply["answer"] is None and reply["source"] is None
    success = citation and reply["answer"] == row["answer"] if expected else abstained
    return dict(success=success, citation=citation, abstained=abstained)


def extract(row):
    words = set(row["question"].lower().split())
    choices = []
    for label, text in row["evidence"].items():
        key, value = text.split(" = ")
        choices.append((len(words.intersection(key.lower().split())), label, value))
    choices.sort(reverse=True)
    if not choices or len(choices) > 1 and choices[0][0] == choices[1][0]:
        return dict(answer=None, source=None)
    return dict(answer=choices[0][2], source=choices[0][1])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--local", action="store_true")
    parser.add_argument("--split", choices=["calibration", "test"], default="test")
    args = parser.parse_args()
    rows = [json.loads(line[4:]) for line in sys.stdin if line.startswith("ROW ")]
    if len({(r["question"], r["mode"]) for r in rows}) != 30 or len(rows) != 30:
        sys.exit("Corpus incomplet ou dupliqué")
    for seed in range(3 if args.local else 1):
        totals = defaultdict(lambda: [0] * 10)
        for row in rows:
            if row["split"] != args.split:
                continue
            if args.local:
                prompt = ('Read records. Extract answer and cite the record ID. '
                          'Use null for both if missing or ambiguous.\n'
                          'Records: {"Z":"Ville = Paris"}\nQuestion: Ville\n'
                          'JSON: {"answer":"Paris","source":"Z"}\n'
                          'Records: {}\nQuestion: Age\n'
                          'JSON: {"answer":null,"source":null}\nRecords: '
                          + json.dumps(row["evidence"], ensure_ascii=False)
                          + "\nQuestion: " + row["question"] + "\nJSON: ")
                reply, seconds, tokens = generate(prompt, seed)
            else:
                reply, seconds, tokens = extract(row), 0, 0
            verdict = grade(row, reply)
            src = row["source"]
            for group in ("all", row["family"]):
                key = (row["mode"], group)
                values = [src in row["top"], src is not None, src in row["evidence"],
                          len(row["evidence"]), verdict["citation"], not src and verdict["abstained"],
                          verdict["success"], 1, seconds, tokens]
                totals[key] = [a + b for a, b in zip(totals[key], values)]
            if not verdict["success"]:
                print("miss", seed, row["mode"], row["question"], flush=True)
        for key, counts in sorted(totals.items()):
            print(seed, *key, *counts, flush=True)


if __name__ == "__main__":
    main()
