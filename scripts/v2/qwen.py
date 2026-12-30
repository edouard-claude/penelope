"""Choix persistant du modèle de texte MLX installé. Aucun téléchargement."""

from pathlib import Path

MODELS = {
    "standard": "Qwen3.5-9B-4bit",
    "heretic": "Qwen3.5-9B-heretic-v2-mlx-4Bit",
    "small": "Qwen3-1.7B-4bit",
}


def selected(root):
    selector = root / ".text-model"
    if selector.is_symlink():
        raise ValueError("Sélecteur redirigé")
    if selector.exists():
        name = selector.read_text().strip()
        if name not in MODELS or not (root / MODELS[name]).is_dir():
            raise ValueError("Modèle sélectionné absent")
        return name
    for name in ("standard", "small"):
        if (root / MODELS[name]).is_dir():
            return name
    raise ValueError("Poids locaux absents")


def write(root, name):
    if name not in MODELS or not (root / MODELS[name]).is_dir():
        raise ValueError("Modèle non installé")
    import tempfile

    with tempfile.NamedTemporaryFile(dir=root, delete=False, mode="w") as f:
        f.write(name + "\n")
    Path(f.name).replace(root / ".text-model")


def request(path, body=None):
    import json
    from http.client import HTTPConnection

    client = HTTPConnection("127.0.0.1", 18282, timeout=90)
    try:
        client.request(
            "GET" if body is None else "POST",
            "/v1/" + path,
            None if body is None else json.dumps(body),
            {"Content-Type": "application/json"},
        )
        response = client.getresponse()
        if response.status != 200:
            raise RuntimeError("MLX indisponible")
        return json.load(response)
    finally:
        client.close()


def active(root):
    model_id = Path(request("models")["data"][0]["id"]).resolve()
    for name, folder in MODELS.items():
        if (root / folder).is_dir() and (root / folder).resolve() == model_id:
            return name
    raise RuntimeError("Poids chargés non identifiés")


def switch(root, target, restart, idle):
    current = active(root)
    if target == current:
        write(root, target)
        return
    if not idle():
        raise RuntimeError("Un tour est en cours")
    write(root, target)
    try:
        restart()
        if active(root) != target:
            raise RuntimeError("Poids inattendus")
        reply = request(
            "chat/completions",
            {
                "model": "default_model",
                "messages": [{"role": "user", "content": "Réponds uniquement par OK."}],
                "temperature": 0,
                "max_tokens": 16,
                "stream": False,
            },
        )
        if not (reply["choices"][0]["message"]["content"] or "").strip():
            raise RuntimeError("Réponse vide")
    except BaseException:
        write(root, current)
        restart()
        if active(root) != current:
            raise RuntimeError("Retour au modèle précédent non confirmé") from None
        raise


def control(base, profile, targets):
    import contextlib
    import fcntl
    import subprocess

    from migrate import DB, connect

    root = base / "models"

    def idle():
        with contextlib.closing(connect(profile / DB)) as db:
            return not db.execute(
                "select 1 from turn_queue where state in ('pending','leased') limit 1"
            ).fetchone()

    def restart():
        subprocess.run([base / "service.py", "restart", "mlx"], check=True)

    if targets:
        if len(targets) != 1 or targets[0] not in MODELS:
            raise SystemExit("model [standard|heretic|small]")
        with (base / "tmp/model.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            switch(root, targets[0], restart, idle)
    print("MLX actif", MODELS[active(root)])
    print("Prochain démarrage", MODELS[selected(root)])
