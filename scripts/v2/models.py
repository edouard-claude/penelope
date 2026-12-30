"""Adaptateurs MLX sur boucle locale. Poids déjà présents, une génération à la fois."""

import sys
from pathlib import Path

if sys.argv[1] == "mlx":
    from mlx_lm import server

    # Le serveur ne doit jamais résoudre un modèle arbitraire reçu sur HTTP.
    base_load = server.ModelProvider.load

    def fixed(self, model_path, adapter_path=None, draft_model_path=None):
        if (
            model_path not in ("default_model", self.cli_args.model)
            or adapter_path
            or draft_model_path not in (None, "default_model")
        ):
            raise ValueError("Modèle local non installé")
        return base_load(self, "default_model", None, "default_model")

    server.ModelProvider.load = fixed
    # En coexistence, seuls les contrôles explicites du propriétaire sont exposés.
    chat = server.APIHandler.handle_chat_completions

    def passive(self):
        self.body.pop("tools", None)
        self.max_tokens = min(768, self.max_tokens)
        self.chat_template_kwargs = {"enable_thinking": False}
        if any(
            not isinstance(m.get("content"), (str, type(None)))
            for m in self.body["messages"]
        ):
            raise ValueError("Texte uniquement en coexistence")
        return chat(self)

    server.APIHandler.handle_chat_completions = passive
    model = Path.cwd() / "Qwen3.5-9B-4bit"
    if not model.is_dir():
        model = Path.cwd() / "Qwen3-1.7B-4bit"
    if not model.is_dir():
        raise RuntimeError("Poids locaux absents")
    sys.argv = [
        "mlx_lm.server",
        "--model",
        str(model),
        "--host",
        "127.0.0.1",
        "--port",
        "18282",
        "--allowed-origins",
        "http://127.0.0.1",
        "--prompt-concurrency",
        "1",
        "--decode-concurrency",
        "1",
        "--prompt-cache-size",
        "2",
        "--max-tokens",
        "768",
        "--log-level",
        "ERROR",
        "--chat-template-args",
        '{"enable_thinking":false}',
    ]
    server.main()
else:
    import uvicorn
    from fastapi.responses import Response
    from mlx_audio import server

    base_load = server.model_provider.load_model

    def fixed(name):
        if (
            name
            not in (
                "whisper-small-mlx",
                "parakeet-tdt-0.6b-v3",
                "Voxtral-4B-TTS-2603-mlx-4bit",
            )
            or not (Path.cwd() / name).is_dir()
        ):
            raise ValueError("Modèle vocal absent")
        engine = base_load(str(Path.cwd() / name))
        # Certains paquets MLX ne contiennent que les poids et la configuration.
        if name == "whisper-small-mlx" and getattr(engine, "_processor", None) is None:
            from transformers import WhisperProcessor

            engine._processor = WhisperProcessor.from_pretrained(
                "openai/whisper-tiny", local_files_only=True
            )
        return engine

    server.model_provider.load_model = fixed

    @server.app.middleware("http")
    async def restrict(request, call_next):
        if request.headers.get("origin") or request.url.path not in (
            "/v1/models",
            "/v1/audio/transcriptions",
            "/v1/audio/speech",
        ):
            return Response(status_code=403)
        return await call_next(request)

    uvicorn.run(
        server.app, host="127.0.0.1", port=18283, access_log=False, log_level="error"
    )
