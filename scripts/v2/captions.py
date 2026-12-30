"""Sous-titres publics sur demande dans un seul sujet Telegram. Aucun accès au modèle."""

import http.client
import json
import re
import subprocess as sp
import tempfile
import threading
import time
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

ID = re.compile(r"[a-zA-Z0-9_-]{11}")
ANON = 1087968824
HELP = "Envoie /youtube suivi du lien dans Dose pour lire les sous-titres publics. Utilise un nouveau message, sans transfert."
METHOD = "readPublicCaptions"
MAX = 4 * 1024 * 1024


def video(link):
    if len(link) > 1024 or not link.isascii() or any(ord(c) <= 32 for c in link):
        return None
    try:
        url = urlsplit(link)
    except ValueError:
        return None
    if url.scheme != "https":
        return None
    if url.netloc == "youtu.be":
        v = url.path[1:]
    elif url.netloc in {"youtube.com", "www.youtube.com", "m.youtube.com"}:
        if url.path == "/watch":
            ids = parse_qs(url.query).get("v", [])
            v = ids[0] if len(ids) == 1 else ""
        elif url.path.startswith(("/shorts/", "/live/")):
            v = url.path.split("/", 2)[2]
        else:
            return None
    else:
        return None
    return v if ID.fullmatch(v) else None


def transcript(raw):
    events = json.loads(raw)["events"]
    lines = []
    for event in events:
        text = "".join(item.get("utf8", "") for item in event.get("segs", []))
        text = " ".join(text.split())
        if not text:
            continue
        seconds = int(event["tStartMs"]) // 1000
        lines.append(f"[{seconds // 60:02}:{seconds % 60:02}] {text}")
    result = "\n".join(lines)
    if not result or len(result.encode()) > 750000:
        raise ValueError("Sous-titres vides ou trop longs")
    return result


def metadata(vid):
    if not ID.fullmatch(vid):
        raise ValueError()
    with tempfile.TemporaryDirectory(
        dir=Path(__file__).resolve().parent / "tmp"
    ) as work:
        profile = (
            '(version 1)(allow default)(deny file-write*)(deny file-read* (subpath "/Users"))'
            "(allow file-read* file-write* (subpath " + json.dumps(work) + "))"
        )
        cmd = [
            "/usr/bin/sandbox-exec",
            "-p",
            profile,
            "/opt/homebrew/bin/yt-dlp",
            "--ignore-config",
            "--no-plugin-dirs",
            "--no-cache-dir",
            "--no-playlist",
            "--no-js-runtimes",
            "--no-remote-components",
            "--skip-download",
            "--no-update",
            "--no-warnings",
            "--socket-timeout",
            "12",
            "--retries",
            "0",
            "--extractor-retries",
            "0",
            "--simulate",
            "-J",
            "--",
            "https://www.youtube.com/watch?v=" + vid,
        ]
        output = sp.run(
            cmd,
            stdin=sp.DEVNULL,
            stdout=sp.PIPE,
            stderr=sp.DEVNULL,
            cwd=work,
            env={
                "HOME": work,
                "TMPDIR": work,
                "PATH": "/opt/homebrew/bin:/usr/bin:/bin",
                "LANG": "en_US.UTF-8",
            },
            timeout=48,
            check=True,
        )
        return json.loads(output.stdout)


def track(meta, vid):
    if (
        meta.get("id") != vid
        or meta.get("availability") != "public"
        or meta.get("live_status") not in ("not_live", "was_live")
    ):
        return None
    manual = meta.get("subtitles") or {}
    auto = meta.get("automatic_captions") or {}
    choices = [(manual, "fr"), (auto, "fr-orig"), (manual, "en"), (auto, "en-orig")]
    choices.extend((manual, k) for k in manual)
    choices.extend((auto, k) for k in auto if k.endswith("-orig"))
    for source, lang in choices:
        if not re.fullmatch("[a-zA-Z0-9-]{2,30}", lang):
            continue
        for entry in source.get(lang, []):
            if entry.get("ext") != "json3":
                continue
            u = urlsplit(entry["url"])
            if (
                u.scheme == "https"
                and u.netloc == "www.youtube.com"
                and u.path == "/api/timedtext"
                and parse_qs(u.query).get("v") == [vid]
            ):
                return u.path + "?" + u.query, lang, source is auto
    return None


def fetch(vid):
    selected = track(metadata(vid), vid)
    if not selected:
        return {"error": "Aucune piste publique compatible trouvée pour ce lien."}
    path, lang, auto = selected
    client = http.client.HTTPSConnection("www.youtube.com", timeout=15)
    try:
        client.request("GET", path, headers={"Accept-Encoding": "identity"})
        r = client.getresponse()
        if r.status == 429:
            return {
                "error": "YouTube limite temporairement les lectures. Réessaie plus tard."
            }
        raw = r.read(MAX + 1)
        if r.status != 200 or len(raw) > MAX:
            raise ValueError()
        kind = "automatiques" if auto else "publiés"
        return {
            "body": f"Sous-titres {kind} ({lang})\nhttps://www.youtube.com/watch?v={vid}\n\n"
            + transcript(raw)
        }
    finally:
        client.close()


class Grants:
    def __init__(self, scope, bot):
        self.scope = scope
        self.bot = bot.lower()
        self.lock = threading.Lock()
        self.busy = threading.Lock()
        self.pending = {}

    def mark(self, update):
        update.pop("_local_captions", None)
        m = update.get("message") or {}
        if not self.scope or (
            m.get("chat", {}).get("id"),
            m.get("message_thread_id"),
        ) != (self.scope["chat"], self.scope["topic"]):
            return
        text = (m.get("text") or "").strip()
        if not text:
            return
        words = text.split()
        cmd = words[0].lower()
        if cmd.startswith("/youtube@") and cmd != "/youtube@" + self.bot:
            return
        explicit = cmd in ("/youtube", "/youtube@" + self.bot)
        if not explicit and not any(video(w) for w in words):
            return
        user = m.get("from", {}).get("id")
        owner = user == self.scope["owner"] and "sender_chat" not in m
        admin = (
            user == ANON and m.get("sender_chat", {}).get("id") == self.scope["chat"]
        )
        if not owner and not admin:
            return
        update["_local_captions"] = "help"
        if any(
            k in m
            for k in (
                "forward_origin",
                "forward_from",
                "forward_from_chat",
                "forward_sender_name",
                "forward_date",
                "via_bot",
                "external_reply",
                "quote",
                "is_automatic_forward",
            )
        ) or any(
            e.get("type") in ("blockquote", "expandable_blockquote", "code", "pre")
            for e in m.get("entities", [])
        ):
            return
        phrase = " ".join(words[:-1]).lower()
        natural = owner and phrase in {
            "transcris",
            "récupère le transcript",
            "récupère les sous-titres",
            "transcription",
            "sous-titres",
        }
        if not ((explicit and len(words) == 2) or natural):
            return
        vid = video(words[-1])
        if not vid:
            return
        now = time.monotonic()
        with self.lock:
            self.pending = {k: v for k, v in self.pending.items() if v[0] > now}
            if len(self.pending) >= 16:
                return
            self.pending[update["update_id"]] = (now + 120, vid)
        update["_local_captions"] = "read"

    def redeem(self, request):
        with self.lock:
            grant = self.pending.pop(request.get("update_id"), None)
        if not grant or grant[0] < time.monotonic():
            return {"error": HELP}
        if not self.busy.acquire(False):
            return {"error": "Une lecture est déjà en cours. Réessaie après sa fin."}
        try:
            return fetch(grant[1])
        except (
            sp.SubprocessError,
            OSError,
            http.client.HTTPException,
            ValueError,
            KeyError,
            TypeError,
            AttributeError,
        ):
            return {
                "error": "Lecture des sous-titres impossible pour le moment. Aucun contenu vérifié."
            }
        finally:
            self.busy.release()
