"""Surface locale du compagnon, sans worker distant ni deuxième consommateur."""

import contextlib
import json
import os
import re
import socket
import socketserver
import sqlite3
import subprocess
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from migrate import DB, connect, digest, dump, thread

R = Path(os.environ["PENELOPE_HOME"])
B = Path(__file__).resolve().parent
C = R / "companion"
SOCKET = R.with_suffix(".surface")
LOCK = threading.RLock()
POOL = ThreadPoolExecutor(max_workers=4)
MAX = 98304


def rpc(method, **params):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(300)
        sock.connect(str(R / "state/rpc.sock"))
        packet = {
            "jsonrpc": "2.0",
            "id": 1,
            "auth": (R / "state/rpc.token").read_text().strip(),
            "method": method,
            "params": params,
        }
        sock.sendall(dump(packet).encode() + b"\n")
        return json.loads(sock.makefile("rb").readline(8 << 20))["result"]


def valid(k):
    return isinstance(k, str) and re.fullmatch(
        "ui-(main|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})", k
    )


def bind(key, sid):
    if not valid(key) or not re.fullmatch("s_[A-Za-z0-9]{26}", sid):
        raise ValueError()
    tmp = C / str(uuid.uuid4())
    tmp.write_text(sid)
    try:
        os.link(tmp, C / key)
    except FileExistsError:
        pass
    finally:
        tmp.unlink()
    if (C / key).read_text() != sid:
        raise ValueError("Collision de fil")


def init():
    global ledger
    C.mkdir(exist_ok=True)
    ledger = sqlite3.connect(C / "local.sqlite", check_same_thread=False)
    ledger.executescript("""
    create table if not exists receipts(id text primary key, thread text, fingerprint text, state text,
        boundary integer, approval text, created integer);
    create table if not exists notes(session text, name text, value text, primary key(session,name));
    update receipts set state='uncertain' where state='started';
    """)
    with contextlib.closing(connect(R / DB)) as db:
        if db.execute("select 1 from sqlite_master where name='v1_import'").fetchone():
            for (sid,) in db.execute(
                "select target from v1_import join sessions on sessions.id=target where v1_import.kind='sessions'"
            ):
                bind(thread(sid), sid)


def send(sid, key, text):
    state = "uncertain"
    approval = None
    try:
        result = rpc("chat.send", session=sid, text=text)
        approval = result.get("approval_id")
        if result.get("outcome") == "answered" or approval:
            state = "answered"
    except (OSError, KeyError, ValueError):
        pass
    with LOCK, ledger:
        ledger.execute(
            "update receipts set state=?,approval=? where id=?", (state, approval, key)
        )


def accept(p, db):
    key = p["id"]
    if not valid(key):
        raise ValueError()
    prev = ledger.execute(
        "select fingerprint from receipts where id=?", (key,)
    ).fetchone()
    if prev:
        if prev[0] != digest(p):
            raise ValueError("Identifiant réutilisé")
        return
    name = p["session"]
    if p["op"] == "note":
        title = p["name"]
        v = p.get("value")
        if (
            not (valid(name) or (name == "ui-titles-v1" and valid(title)))
            or len(title) > 128
            or len(v or "") > 4096
        ):
            raise ValueError()
        with ledger:
            ledger.execute(
                "insert or replace into notes values(?,?,?)", (name, title, v)
            )
            ledger.execute(
                "insert into receipts values(?,?,?,'note',0,null,unixepoch())",
                (key, name, digest(p)),
            )
        return
    if (
        p["op"] != "ask"
        or not valid(name)
        or p.get("model")
        or not 0 < len(p["text"].strip()) <= 32000
    ):
        raise ValueError()
    if not (C / name).exists():
        bind(name, rpc("session.new", title=name)["id"])
    sid = (C / name).read_text()
    if not db.execute(
        "select 1 from sessions where id=? and kind='chat' and state='active'", (sid,)
    ).fetchone():
        raise ValueError()
    if ledger.execute(
        "select 1 from receipts where thread=? and state='started'", (name,)
    ).fetchone():
        raise BlockingIOError()
    boundary = db.execute(
        "select coalesce(max(seq),0) from messages where session_id=?", (sid,)
    ).fetchone()[0]
    with ledger:
        ledger.execute(
            "insert into receipts values(?,?,?,'started',?,null,unixepoch())",
            (key, name, digest(p), boundary),
        )
    POOL.submit(send, sid, key, p["text"])


def projection(db):
    turns = []
    notes = []
    pending = False
    for f in sorted(C.glob("ui-*")):
        if not valid(f.name) or f.is_symlink():
            continue
        sid = f.read_text()
        session = db.execute(
            "select title from sessions where id=? and kind='chat'", (sid,)
        ).fetchone()
        if not session:
            continue
        if session[0] and not valid(session[0]):
            notes.append(
                {"session": "ui-titles-v1", "name": f.name, "value": session[0][:60]}
            )
        last = ledger.execute(
            "select state,boundary,approval from receipts where thread=? and state<>'note' order by rowid desc limit 1",
            (f.name,),
        ).fetchone()
        pending |= bool(last and last[0] == "started")
        current = None
        for seq, role, raw in db.execute(
            """select seq,role,content from messages where session_id=?
                and role in ('user','assistant') and sealed<>2 order by seq""",
            (sid,),
        ):
            text = "\n".join(
                b["text"] for b in json.loads(raw)["blocks"] if b.get("type") == "text"
            )
            if not text.strip():
                continue
            if role == "user" or current is None:
                current = {
                    "session": f.name,
                    "id": thread(sid + ":" + str(seq)),
                    "question": text if role == "user" else "",
                    "result": {"host": "mac", "state": "answered", "text": ""},
                }
                turns.append(current)
                if last and seq > last[1] and role == "user":
                    current["result"].update(state=last[0], approval_id=last[2])
                    last = None
            if role == "assistant":
                result = current["result"]
                result["text"] = (result["text"] + "\n" + text).strip()
        if current is None and f.name != "ui-main":
            turns.append(
                {
                    "session": f.name,
                    "id": thread(sid + ":empty"),
                    "question": "",
                    "result": {
                        "host": "mac",
                        "state": "answered",
                        "text": "Conversation sans message.",
                    },
                }
            )
    notes.extend(
        {"session": s, "name": n, "value": v}
        for s, n, v in ledger.execute("select * from notes")
    )
    return {
        "turns": turns,
        "notes": notes,
        "queue": "started" if pending else "idle",
        "presence": {"state": "mac", "control": True},
        "routing": 1,
    }


def admin(packet, mobile):
    method = packet.get("method")
    p = packet["params"]
    name = p.get("name")
    arg = p.get("input", "")
    if method == "ui.command":
        if not (
            name in ("status", "context", "usage")
            or (name == "mission" and arg in ("", "status"))
            or (
                name == "projet"
                and (
                    not arg
                    or arg.split(" ")[0]
                    in (
                        ":liste",
                        ":profil",
                        ":candidats",
                        ":chercher",
                        ":bilan",
                        ":source",
                    )
                    or arg in (":veille liste", ":veille inbox")
                )
            )
        ):
            return {"error": "denied"}
    elif not mobile or method not in ("ui.approvals", "ui.decide", "ui.read"):
        return {"error": "denied"}
    envelope = {
        "packet": packet,
        "grants": {
            "settings": method == "ui.command",
            "decisions": mobile,
            "reads": True,
        },
    }
    return json.loads(
        subprocess.check_output(
            [B / "bin/penelope-companion"], input=dump(envelope).encode(), timeout=12
        )
    )


def handle(raw, mobile=False):
    global previous, revision
    if len(raw) > MAX:
        raise ValueError()
    p = json.loads(raw)
    if not (R / "state/rpc.sock").is_socket():
        raise OSError()
    if "admin" in p:
        return admin(p["admin"], mobile)
    with LOCK, contextlib.closing(connect(R / DB)) as db:
        if p["op"] != "poll":
            accept(p, db)
        db.execute("begin")
        body = projection(db)
        fp = digest(body)
        if fp != previous:
            previous, revision = fp, time.time_ns() // 1000
        if p.get("since") == revision:
            body["turns"] = []
        return dict(body, seq=revision)


class Local(socketserver.StreamRequestHandler):
    def handle(self):
        self.request.settimeout(16)
        try:
            raw = self.rfile.readline(MAX + 2)
            mobile = raw.startswith(b"\x01")
            self.wfile.write(dump(handle(raw[1:] if mobile else raw, mobile)).encode())
        except (
            OSError,
            ValueError,
            TypeError,
            KeyError,
            AttributeError,
            sqlite3.Error,
            subprocess.SubprocessError,
        ):
            self.wfile.write(b"null")


class Web(SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(B / "web"), **kwargs)

    def log_message(self, *args):
        pass

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Frame-Options", "DENY")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header(
            "Content-Security-Policy",
            "default-src 'self' blob: data:; script-src 'self' 'unsafe-inline' 'unsafe-eval' blob:; style-src 'self' 'unsafe-inline'; connect-src 'self' ws://127.0.0.1:*; frame-ancestors 'none'",
        )
        super().end_headers()

    def do_POST(self):
        host = "127.0.0.1:18284"
        if (
            self.path != "/surface"
            or self.headers.get("Host") != host
            or self.headers.get("Origin") != "http://" + host
            or self.headers.get("X-Penelope") != "v2"
        ):
            return self.send_error(403)
        try:
            n = int(self.headers["Content-Length"])
            if not 0 < n <= MAX:
                raise ValueError()
            data = dump(handle(self.rfile.read(n))).encode()
        except (
            OSError,
            ValueError,
            TypeError,
            KeyError,
            AttributeError,
            sqlite3.Error,
            subprocess.SubprocessError,
        ):
            return self.send_error(503)
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


previous = revision = None
if __name__ == "__main__":
    os.umask(0o077)
    init()
    if SOCKET.is_socket() and not SOCKET.is_symlink():
        SOCKET.unlink()
    with socketserver.ThreadingUnixStreamServer(str(SOCKET), Local) as local:
        threading.Thread(target=local.serve_forever, daemon=True).start()
        ThreadingHTTPServer(("127.0.0.1", 18284), Web).serve_forever()
