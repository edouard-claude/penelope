"""Contrôle du port mTLS et des droits effectifs, sans écrire dans le journal."""
import os
import socket
import ssl
from urllib.parse import urlsplit

env = os.environ
url = urlsplit(env["PENELOPE_NATS_URL"])
device = env["PENELOPE_NATS_DEVICE"]
other = "mac" if device != "mac" else "vps"


def connect(cert=True, legacy=False):
    context = ssl.create_default_context(cafile=env["PENELOPE_NATS_CA"])
    if legacy:
        context.maximum_version = ssl.TLSVersion.TLSv1_2
    if cert:
        context.load_cert_chain(env["PENELOPE_NATS_CERT"], env["PENELOPE_NATS_KEY"])
    sock = socket.create_connection((url.hostname, url.port), timeout=8)
    return context.wrap_socket(sock, server_hostname=url.hostname)


for cert, legacy in [(False, False), (True, True)]:
    try:
        with connect(cert, legacy) as s:
            if s.recv(4096):
                raise RuntimeError("Accès sans certificat ou en TLS 1.2")
    except (ssl.SSLError, ConnectionResetError):
        pass

with connect() as s:
    f = s.makefile("rb")
    if s.version() != "TLSv1.3" or not f.readline().startswith(b"INFO "):
        raise RuntimeError("Négociation NATS invalide")
    s.sendall(b'CONNECT {"verbose":false}\r\nPING\r\n')
    if f.readline().strip() != b"PONG":
        raise RuntimeError("Authentification refusée")
    for cmd in [f"SUB _INBOX.{other}.> 1", "SUB > 2", "SUB penelope.sync.v1 3",
                "PUB $JS.API.STREAM.LIST 0\r\n", "PUB penelope.sync.test 0\r\n"]:
        s.sendall((cmd + "\r\nPING\r\n").encode())
        if b"Permissions Violation" not in f.readline() or f.readline().strip() != b"PONG":
            raise RuntimeError("Vérifier les droits de " + cmd)
print(device, "TLS 1.3, certificat obligatoire, cinq refus vérifiés")
