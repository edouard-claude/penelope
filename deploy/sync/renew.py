"""Renouvellement mTLS. Seuls les certificats publics transitent par SSH."""
import datetime
import fcntl
import json
import os
from pathlib import Path
import socket
import ssl
import subprocess
import sys
import tempfile
import time

HOME = Path.home()
CA = HOME / ".penelope-sync-ca"
MAC = HOME / "Library/Application Support/PenelopeSync"
VPS = Path("/opt/penelope-sync")
DAY = 86400
REMOTE = ("server", "vps", "gateway")
os.umask(0o077)
os.environ["PATH"] = ("/opt/homebrew/bin:" if sys.platform == "darwin" else "") + "/usr/bin:/bin"


def run(*args, data=None, cwd=None, timeout=20):
    return subprocess.run(args, cwd=cwd, input=data, text=True, capture_output=True,
                          check=True, timeout=timeout).stdout


def valid(path, days):
    return subprocess.run(["openssl", "x509", "-in", path, "-noout", "-checkend",
                           str(days * DAY)], capture_output=True, timeout=5).returncode == 0


def replace(path, text):
    with tempfile.NamedTemporaryFile(dir=path.parent, mode="w", delete=False) as out:
        out.write(text)
        out.flush()
        os.fsync(out.fileno())
    os.replace(out.name, path)


def folder(name):
    return MAC / "mac" if name == "mac" else VPS / "secrets" / name


def leaf(name):
    return folder(name) / (name + ".crt")


def der(text):
    return ssl.PEM_cert_to_DER_cert(text)


def check(name, text):
    # Une seule feuille, même clé locale, même identité et bon usage.
    if ssl.DER_cert_to_PEM_cert(der(text)) != text:
        raise ValueError("PEM invalide")
    server = name == "server"
    identity = "DNS:" + hostname() + ", IP Address:127.0.0.1" if server else "email:" + name + "@penelope.invalid"
    info = run("openssl", "x509", "-noout", "-ext", "subjectAltName", data=text)
    if info.splitlines()[-1].strip() != identity:
        raise ValueError("SAN invalide")
    purpose = "sslserver" if server else "sslclient"
    issuer = CA / "clients.crt" if name == "mac" else folder("vps" if server else "server") / "ca.crt"
    run("openssl", "verify", "-purpose", purpose, "-CAfile", issuer,
        "-attime", str(int(time.time()) + 90 * DAY), data=text)
    pub = run("openssl", "pkey", "-in", folder(name) / (name + ".key"), "-pubout")
    if run("openssl", "x509", "-noout", "-pubkey", data=text) != pub:
        raise ValueError("clé incompatible")
    if valid(leaf(name), 0):
        def expiry(pem):
            return ssl.cert_time_to_seconds(run("openssl", "x509", "-noout", "-enddate",
                                               data=pem).strip().split("=", 1)[1])
        if expiry(text) <= expiry(leaf(name).read_text()):
            raise ValueError("retour à une ancienne échéance interdit")


def probe(name, server):
    ctx = ssl.create_default_context(cafile=str(folder(name) / "ca.crt"))
    ctx.minimum_version = ssl.TLSVersion.TLSv1_3
    ctx.load_cert_chain(leaf(name), folder(name) / (name + ".key"))
    host = hostname() if name == "mac" else "127.0.0.1"
    with socket.create_connection((host, 4222), timeout=6) as tcp:
        with ctx.wrap_socket(tcp, server_hostname=host) as sock:
            if sock.getpeercert(True) != der(server):
                raise ValueError("certificat servi différent")
            with sock.makefile("rb") as f:
                if not f.readline(65536).startswith(b"INFO "):
                    raise ValueError("NATS absent")
                sock.sendall(b'CONNECT {"verbose":false}\r\nPING\r\n')
                if f.readline(1024).strip() != b"PONG":
                    raise ValueError("identité refusée")


def reload_server():
    run("docker", "compose", "exec", "-T", "journal", "nats-server", "-t",
        "-c", "/etc/nats/penelope.conf", cwd=VPS)
    run("docker", "compose", "kill", "-s", "SIGHUP", "journal", cwd=VPS)
    for attempt in range(10):
        time.sleep(0.3)
        try:
            probe("vps", leaf("server").read_text())
            return
        except Exception:
            if attempt == 9:
                raise


def install(bundle):
    if set(bundle) not in (set(REMOTE), {"mac"}):
        raise ValueError("lot invalide")
    old = {name: leaf(name).read_text() for name in bundle}
    for name, text in bundle.items():
        check(name, text)
    try:
        for name, text in bundle.items():
            replace(leaf(name), text)
        if "server" in bundle:
            reload_server()
            probe("gateway", bundle["server"])
            run("docker", "compose", "exec", "-T", "standby", "sh", "/app/worker.sh",
                "status", cwd=VPS)
        else:
            run(MAC / "mac.sh", "status")
    except Exception:
        for name, text in old.items():
            replace(leaf(name), text)
        if "server" in bundle:
            reload_server()
        raise


def remote(bundle):
    result = run("ssh", "-F", "/dev/null", "-oBatchMode=yes", "-oIdentitiesOnly=yes",
                 "-oStrictHostKeyChecking=yes", "-oConnectTimeout=10", "-oIdentityAgent=none",
                 "-i", MAC / "renew_ed25519", "root@" + hostname(), "renew",
                 data=json.dumps(bundle), timeout=85)
    return json.loads(result)


def issue(names):
    with tempfile.TemporaryDirectory(dir=CA) as tmp:
        for name in names:
            ca = "servers" if name == "server" else "clients"
            for filename in (name + ".csr", ca + ".crt", ca + ".key"):
                (Path(tmp) / filename).symlink_to(CA / filename)
            run("sh", MAC / "pki.sh", "sign", name, hostname(), cwd=tmp)
        return {n: (Path(tmp) / (n + ".crt")).read_text() for n in names}


def renew(force):
    if not all(valid(CA / (c + ".crt"), 210) for c in ("servers", "clients")):
        raise RuntimeError("rotation des autorités requise")
    status = remote({})
    if force or status["due"]:
        status = remote(issue(REMOTE))
    if force or not valid(leaf("mac"), 60):
        install(issue(["mac"]))
    probe("mac", status["server"])
    if status["due"]:
        raise RuntimeError("échéance proche sur le VPS")


def serve():
    if os.getenv("SSH_ORIGINAL_COMMAND") != "renew":
        raise ValueError("commande refusée")
    bundle = json.loads(sys.stdin.read(8193))
    if bundle != {}:
        if not isinstance(bundle, dict) or set(bundle) != set(REMOTE):
            raise ValueError("lot distant invalide")
        install(bundle)
    print(json.dumps({"due": not all(valid(leaf(n), 60) for n in REMOTE),
                      "server": leaf("server").read_text()}))


def hostname():
    base = MAC if sys.platform == "darwin" else VPS
    host = (base / "renew.host").read_text().strip()
    labels = host.split(".")
    if (len(host) > 253 or not host.isascii() or
            any(not part or len(part) > 63 or part.startswith("-") or part.endswith("-")
                or not part.replace("-", "").isalnum() for part in labels)):
        raise ValueError("Nom DNS du serveur de synchronisation invalide")
    return host


def main():
    mac = sys.platform == "darwin"
    base = MAC if mac else VPS
    mode = sys.argv[1:] or ["daily"]
    with (base / "renew.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if not mac and mode == ["serve"]:
            serve()
            return
        alert = base / "renew.failed"
        try:
            if mac and mode in (["daily"], ["force"]):
                renew(mode == ["force"])
            elif not mac and mode == ["watch"]:
                probe("vps", leaf("server").read_text())
                if not all(valid(leaf(n), 45) for n in REMOTE):
                    raise RuntimeError("moins de 45 jours")
            else:
                raise ValueError("mode inconnu")
        except Exception as exc:
            replace(alert, f"{datetime.datetime.now().isoformat()} {type(exc).__name__}: {exc}\n")
            if mac:
                run("osascript", "-e", 'display notification "Échec du contrôle ou du renouvellement mTLS. Voir PenelopeSync/renew.failed." with title "Pénélope" sound name "Glass"')
            else:
                run("logger", "-p", "daemon.alert", "-t", "penelope-mtls", alert.read_text())
            raise
        alert.unlink(missing_ok=True)
        replace(base / "renew.ok", datetime.datetime.now().isoformat() + "\n")


if __name__ == "__main__":
    main()
