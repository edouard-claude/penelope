#!/opt/homebrew/bin/python3.14
"""Accès réseau local volontaire et temporaire. TLS-PSK compatible avec Wire.swift."""

import base64
import ipaddress
import os
import secrets
import socket
import socketserver
import ssl
import struct
import subprocess
import threading
from pathlib import Path

BASE = Path(__file__).resolve().parent
SURFACE = Path.home() / ".penelope-v2-local.surface"


def tls(key):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.maximum_version = context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.set_ciphers("PSK-AES128-GCM-SHA256")
    context.set_psk_server_callback(
        lambda identity: key if identity == "penelope-voice-local-v2" else b""
    )
    return context


class Request(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(12)
        try:
            with (
                self.server.context.wrap_socket(self.request, server_side=True) as s,
                s.makefile("rb") as src,
            ):
                length = struct.unpack(">I", src.read(4))[0]
                if not 1 < length < 98305 or src.read(1) != b"\x01":
                    return
                raw = src.read(length - 1)
                if len(raw) != length - 1 or b"\n" in raw:
                    return
                with socket.socket(socket.AF_UNIX) as client:
                    client.settimeout(14)
                    client.connect(str(SURFACE))
                    client.sendall(b"\x01" + raw + b"\n")
                    data = client.makefile("rb").read(8388609)
                if len(data) <= 8388608:
                    s.sendall(struct.pack(">I", len(data)) + data)
        except (OSError, struct.error):
            return


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, host, key, port=48728):
        self.context = tls(key)
        self.slots = threading.BoundedSemaphore(6)
        super().__init__((host, port), Request)

    def process_request(self, request, address):
        if self.slots.acquire(False):
            super().process_request(request, address)
        else:
            self.shutdown_request(request)

    def process_request_thread(self, *args):
        try:
            super().process_request_thread(*args)
        finally:
            self.slots.release()


if __name__ == "__main__":
    os.umask(0o077)
    if not SURFACE.is_socket():
        raise SystemExit("Démarrer la V2")
    host = subprocess.check_output(["ipconfig", "getifaddr", "en0"], text=True).strip()
    if not ipaddress.IPv4Address(host).is_private:
        raise SystemExit("Wi-Fi privé requis")
    key = secrets.token_bytes(32)
    with Server(host, key) as server:
        qr = subprocess.Popen([BASE / "bin/pair-v2"], stdin=subprocess.PIPE)
        qr.stdin.write(
            b"penelope-wifi-v2|" + host.encode() + b"|" + base64.b64encode(key)
        )
        qr.stdin.close()
        try:
            server.timeout = 1
            while SURFACE.is_socket() and qr.poll() is None:
                server.handle_request()
        except KeyboardInterrupt:
            pass
        finally:
            if qr.poll() is None:
                qr.terminate()
