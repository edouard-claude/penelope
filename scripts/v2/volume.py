"""Volume privé d’un connecteur local. Le secret de montage ne passe que par stdin."""

import hmac
import plistlib
import subprocess
from pathlib import Path

from service import B, R


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def run(*args, password=False, purpose=b"whatsapp"):
    key = None
    if password:
        path = B / "master"
        require(
            path.resolve() == path and not path.stat().st_mode & 0o077,
            "Clé inaccessible",
        )
        master = path.read_bytes()
        require(len(master) == 32, "Clé inattendue")
        key = (
            hmac.digest(master, b"penelope-v2/volume/" + purpose + b"/v1", "sha256")
            .hex()
            .encode()
            + b"\0"
        )
    return subprocess.run(
        ["/usr/bin/hdiutil", *args],
        input=key,
        stdout=subprocess.PIPE,
        timeout=120,
        check=True,
    ).stdout


IMAGE = B / "whatsapp.sparsebundle"
ROOT = R / "data/mcp-data/whatsapp"
MOUNT = ROOT / "private"


def attached():
    if not MOUNT.is_mount():
        return False
    images = plistlib.loads(run("info", "-plist"))["images"]
    return any(
        Path(i["image-path"]).resolve() == IMAGE
        and any(e.get("mount-point") == str(MOUNT) for e in i["system-entities"])
        for i in images
    )


def attach(create=False):
    require(IMAGE.resolve() == IMAGE and MOUNT.resolve() == MOUNT, "Volume redirigé")
    if create:
        require(not IMAGE.exists(), "Volume déjà créé")
        run(
            "create",
            "-quiet",
            "-size",
            "8g",
            "-type",
            "SPARSEBUNDLE",
            "-fs",
            "APFS",
            "-volname",
            "Penelope-V2-WA",
            "-encryption",
            "AES-256",
            "-stdinpass",
            str(IMAGE),
            password=True,
        )
        IMAGE.chmod(0o700)
    require(
        IMAGE.is_dir() and not IMAGE.stat().st_mode & 0o077,
        "Volume absent ou non privé",
    )
    if not attached():
        MOUNT.mkdir(mode=0o700, parents=True, exist_ok=True)
        require(
            not MOUNT.is_mount() and not any(MOUNT.iterdir()), "Point de montage occupé"
        )
        run(
            "attach",
            "-quiet",
            "-nobrowse",
            "-owners",
            "on",
            "-mountpoint",
            str(MOUNT),
            "-stdinpass",
            str(IMAGE),
            password=True,
        )
        require(attached(), "Montage non vérifié")
    if create:
        MOUNT.chmod(0o700)
        (MOUNT / ".metadata_never_index").touch(mode=0o600)
    require(not MOUNT.stat().st_mode & 0o077, "Volume non privé")
    return MOUNT


def detach():
    if attached():
        run("detach", "-quiet", str(MOUNT))
        require(not MOUNT.is_mount(), "Volume toujours utilisé")
