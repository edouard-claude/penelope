"""Pont réservé au client Telegram natif V2. Aucun jeton réel dans le profil."""

import hashlib
import hmac
import http.client
import json
import os
import re
import subprocess as sp
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

BASE = Path(__file__).resolve().parent
if __name__ == "__main__":
    # -I exclut le dossier du script. Seul le répertoire privé V2 est ajouté.
    sys.path.append(str(BASE))

import captions

DIR = BASE / "telegram"
HOST = "api.telegram.org"
PORT = 18285
METHODS = frozenset(
    [
        "getMe",
        "getUpdates",
        "getFile",
        "setMyCommands",
        "sendMessage",
        "sendRichMessage",
        "sendMessageDraft",
        "sendRichMessageDraft",
        "editMessageText",
        "editRichMessage",
        "editMessageReplyMarkup",
        "deleteMessage",
        "sendDocument",
        "sendVoice",
        "sendPhoto",
        "sendChatAction",
        "setMessageReaction",
        "answerCallbackQuery",
        "createForumTopic",
        "editForumTopic",
        "closeForumTopic",
    ]
)
LIMIT = 52 * 1024 * 1024
LOCK = threading.Lock()


def exclusive():
    domain = "gui/" + str(os.getuid())
    job = "com.penelope.daemon"
    disabled = sp.run(
        ["/bin/launchctl", "print-disabled", domain],
        capture_output=True,
        text=True,
        timeout=5,
        check=True,
    )
    if not re.search(r'"com\.penelope\.daemon"\s*=>\s*disabled', disabled.stdout):
        return False
    p = sp.run(
        ["/bin/launchctl", "print", domain + "/" + job],
        check=False,
        capture_output=True,
        timeout=5,
    )
    return p.returncode != 0


def credential():
    result = sp.run(
        [
            "/usr/bin/security",
            "find-generic-password",
            "-a",
            "penelope",
            "-s",
            "penelope.telegram_bot_token",
            "-w",
        ],
        stdin=sp.DEVNULL,
        check=False,
        capture_output=True,
        timeout=16,
    )
    if result.returncode:
        raise RuntimeError("Trousseau indisponible")
    token = result.stdout.strip().decode("ascii")
    if not re.fullmatch("[0-9]+:[A-Za-z0-9_-]{25,}", token):
        raise ValueError()
    return token


def route(path, signature, verb):
    match = re.fullmatch(r"/(file/)?bot([a-f0-9]{64})/([a-zA-Z0-9_./-]{1,512})", path)
    if not match or not hmac.compare_digest(
        hashlib.sha256(match[2].encode()).hexdigest(), signature
    ):
        return None
    name = match[3]
    if match[1]:
        if verb != "GET" or any(s in ("", ".", "..") for s in name.split("/")):
            return None
        return "file/", name
    if verb != "POST" or (name not in METHODS and name != captions.METHOD):
        return None
    return "", name


def call(token, folder, name, verb, data, mime):
    c = http.client.HTTPSConnection(HOST, timeout=85)
    try:
        c.request(
            verb,
            "/" + folder + "bot" + token + "/" + name,
            data,
            {"Content-Type": mime},
        )
        r = c.getresponse()
        content = r.read(LIMIT + 1)
        if len(content) > LIMIT or 300 <= r.status < 400:
            raise ValueError()
        return (
            r.status,
            content,
            r.getheader("Content-Type", "application/octet-stream"),
        )
    finally:
        c.close()


def probe(token):
    username = ""
    for method in ["getMe", "getWebhookInfo"]:
        status, content, _ = call(token, "", method, "POST", b"{}", "application/json")
        data = json.loads(content)
        if status != 200 or not data.get("ok"):
            raise RuntimeError("Auth Telegram")
        if method == "getMe" and (
            not data["result"]["is_bot"]
            or str(data["result"]["id"]) != token.split(":")[0]
        ):
            raise ValueError()
        if method == "getMe":
            username = data["result"]["username"]
        if method == "getWebhookInfo" and data["result"]["url"]:
            raise ValueError()
    return username


def measure(name, code):
    if name not in ("getUpdates", "getMe"):
        return
    with LOCK:
        tmp = DIR / (name + ".tmp")
        tmp.write_text(json.dumps({"at": int(time.time()), "status": code}))
        tmp.replace(DIR / (name + ".json"))


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send_error(self, code, message=None, explain=None):
        self.send_response(code)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def forward(self):
        self.connection.settimeout(20)
        name = ""
        try:
            routing = route(self.path, self.server.signature, self.command)
            if (
                not routing
                or self.headers.get("Host") != f"127.0.0.1:{PORT}"
                or self.headers.get("Origin")
                or self.headers.get("Transfer-Encoding")
            ):
                return self.send_error(403)
            folder, name = routing
            n = int(self.headers.get("Content-Length", "0"))
            if not 0 <= n <= LIMIT:
                return self.send_error(413)
            payload = self.rfile.read(n)
            if len(payload) != n or not (DIR / "enabled").is_file():
                return self.send_error(403)
            if name == "getUpdates" and (
                not exclusive()
                or int(json.loads(payload)["offset"]) < self.server.floor
            ):
                return self.send_error(409)
            if name == captions.METHOD:
                if not exclusive() or n > 128 or not self.server.grants:
                    return self.send_error(403)
                result = self.server.grants.redeem(json.loads(payload))
                status, mime = 200, "application/json"
                body = json.dumps({"ok": True, "result": result}).encode()
            else:
                status, body, mime = call(
                    self.server.credential,
                    folder,
                    name,
                    self.command,
                    payload,
                    self.headers.get("Content-Type", "application/json"),
                )
                if name in ("getMe", "getUpdates"):
                    measure(name, status if json.loads(body).get("ok") else 502)
                if name == "getUpdates" and status == 200 and self.server.grants:
                    response = json.loads(body)
                    for update in response.get("result", []):
                        self.server.grants.mark(update)
                    body = json.dumps(response).encode()
            self.send_response(status)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Content-Type", mime)
            self.end_headers()
            self.wfile.write(body)
        except (
            OSError,
            ValueError,
            KeyError,
            TypeError,
            http.client.HTTPException,
            sp.SubprocessError,
        ):
            measure(name, 502)
            self.send_error(502)

    do_POST = forward
    do_GET = forward


class Server(ThreadingHTTPServer):
    grants = None

    def handle_error(self, request, client_address):
        pass


if __name__ == "__main__":
    os.umask(0o077)
    if not (DIR / "enabled").is_file() or not exclusive():
        raise SystemExit("Consommateur V1 non libéré")
    token = credential()
    username = probe(token)
    with Server(("127.0.0.1", PORT), Handler) as server:
        scope = DIR / "captions.json"
        if scope.is_file():
            server.grants = captions.Grants(json.loads(scope.read_text()), username)
        server.credential = token
        server.signature = (DIR / "client.sha256").read_text().strip()
        server.floor = int((DIR / "enabled").read_text())
        if server.floor < 1:
            raise ValueError()
        server.serve_forever()
