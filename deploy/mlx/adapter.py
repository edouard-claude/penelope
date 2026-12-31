"""Optional offline MLX compatibility shim. The caller supplies allowed weights."""

import os
import sys
from pathlib import Path

if sys.argv[1] == "mlx":
    from mlx_lm import server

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
    chat = server.APIHandler.handle_chat_completions

    def passive(self):
        if os.environ.get("PENELOPE_MLX_TOOLS") != "1":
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

    # mlx-lm 0.31 exposes tokenization only inside its response generator.
    import json
    from threading import Lock

    count_lock = Lock()
    post = server.APIHandler.do_POST

    def counted(self):
        if self.path != "/v1/penelope/token-count":
            return post(self)
        self.close_connection = True
        if self.headers.get("Origin") or self.headers.get_content_type() != "application/json":
            return self.send_error(403)
        try:
            self.connection.settimeout(8)
            size = int(self.headers["Content-Length"])
            if not 0 < size <= 4 * 1024 * 1024:
                return self.send_error(413)
            self.body = json.loads(self.rfile.read(size))
            self.max_tokens, self.stream = 768, False
            generator = self.response_generator
            with count_lock:
                tokenizer = generator.model_provider.tokenizer
                if tokenizer is None:
                    return self.send_error(503)
                tokens, *_ = generator._tokenize(tokenizer, passive(self), self)
                result = str(len(tokens)).encode()
        except Exception:
            return self.send_error(400)
        self.send_response(200)
        self.send_header("Content-Length", str(len(result)))
        self.end_headers()
        self.wfile.write(result)

    server.APIHandler.do_POST = counted

    model = sys.argv[2]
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
            name not in sys.argv[2:]
            or not (Path.cwd() / name).is_dir()
        ):
            raise ValueError("Modèle vocal absent")
        engine = base_load(str(Path.cwd() / name))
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
