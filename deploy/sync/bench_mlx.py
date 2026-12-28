"""Mesure MLX sur le Mac sans écrire dans Pénélope ni relire les conversations."""
import argparse
import json
import time
import urllib.request

ENDPOINT = "http://127.0.0.1:18182/v1/chat/completions"


class LocalOnly(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        raise RuntimeError("Le serveur local a demandé une redirection")


def message(role, text):
    return {"role": role, "content": text}


def measure(label, messages, limit):
    body = json.dumps({
        "model": "default_model", "messages": messages, "temperature": 0,
        "max_tokens": limit, "stream": True, "stream_options": {"include_usage": True},
    }).encode()
    request = urllib.request.Request(ENDPOINT, body, {"Content-Type": "application/json"})
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}), LocalOnly())
    first, usage, reply = None, {}, []
    start = time.monotonic()
    with http.open(request, timeout=600) as response:
        for line in response:
            if not line.startswith(b"data: "):
                continue
            if line.strip() == b"data: [DONE]":
                break
            chunk = json.loads(line[6:])
            if chunk.get("usage"):
                usage = chunk["usage"]
            for choice in chunk.get("choices", []):
                text = choice.get("delta", {}).get("content")
                if text:
                    if first is None:
                        first = time.monotonic()
                    reply.append(text)
    if first is None or not usage.get("prompt_tokens"):
        raise RuntimeError("Flux incomplet ou compteurs absents")
    print(json.dumps({
        "etape": label, "entree": usage["prompt_tokens"],
        "cache": usage.get("prompt_tokens_details", {}).get("cached_tokens"),
        "sortie": usage.get("completion_tokens"),
        "premier_fragment_s": round(first - start, 2),
        "total_s": round(time.monotonic() - start, 2),
    }), flush=True)
    return "".join(reply)


def benchmark(long_context):
    # Intercaler une requête indépendante, comme la revue de mémoire après un tour.
    system, history, review = (995, 1540, 290) if long_context else (90, 225, 120)
    chat = [
        message("system", "Test local. Réponds brièvement. " + "Un historique de conversation. " * system),
        message("user", "Document à conserver pour la suite. "
                + "Les montagnes et les plaines du nord ont un climat doux. " * history
                + "Réponds simplement OK."),
    ]
    answer = measure("historique", chat, 8)
    measure("revue", [
        message("system", "Lecture auxiliaire. Réponds OK."),
        message("user", "Texte de revue. " * review),
    ], 6)
    measure("question", chat + [
        message("assistant", answer),
        message("user", "Quel climat est décrit dans le document ?"),
    ], 32)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--long", action="store_true", help="Historique long, plusieurs minutes de calcul")
    benchmark(parser.parse_args().long)
