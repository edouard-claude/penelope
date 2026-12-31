#!/bin/bash
# Installation initiale locale du couple de worktrees V2. Aucun démarrage implicite.
set -eu
umask 077
cd "$(dirname "$0")/../.."
base="$HOME/.local/penelope-v2"
root="$HOME/.penelope-v2-local"
ui="$PWD/../penelope-ui"
for path in "$base" "$root" "$HOME/Applications/Pénélope V2.app"; do
  if test -e "$path" || test -L "$path"; then echo "Destination déjà utilisée : $path"; exit 1; fi
done
for repo in . "$ui";do test "$(git -C "$repo" branch --show-current)" = v2;done
# Refuser une archive absente ou altérée avant de créer le profil et sa clé.
test -s "$ui/target/rtc/rtc.zip"
"$ui/tools/rtc.sh"
test -x /opt/homebrew/bin/python3.14
test -x "$HOME/.cargo/bin/dx"
for engine in mlx audio; do
  package=mlx-lm
  if test "$engine" = audio; then package=mlx-audio; fi
  test -x "$HOME/Library/Application Support/PenelopeSync/$engine/bin/python" || test -x "$HOME/.local/share/uv/tools/$package/bin/python"
done
hub="$HOME/.cache/huggingface/hub"
llm=Qwen3.5-9B-4bit
stt=whisper-small-mlx
if ! test -d "$hub/models--mlx-community--$llm/snapshots"; then llm=Qwen3-1.7B-4bit; fi
if test -d "$hub/models--mlx-community--parakeet-tdt-0.6b-v3/snapshots" && test "$llm" = Qwen3-1.7B-4bit; then stt=parakeet-tdt-0.6b-v3; fi
for name in "$llm" "$stt" Voxtral-4B-TTS-2603-mlx-4bit;do
  set -- "$hub/models--mlx-community--$name/snapshots/"*
  test "$#" = 1 && test -d "$1" || exit 1
done
if test "$stt" = whisper-small-mlx; then test -d "$hub/models--openai--whisper-tiny"; fi
test "$(df -k "$HOME" | awk 'NR==2{print $4}')" -gt 62914560
export CARGO_BUILD_JOBS=3 CARGO_NET_OFFLINE=true CARGO_CACHE_AUTO_CLEAN_FREQUENCY=never
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
unset PENELOPE_HOME PENELOPE_V2_HOME
mkdir -p "$base"/{bin,tmp,logs,home/.cache/huggingface/hub,models,backups}
for name in "$llm" "$stt" Voxtral-4B-TTS-2603-mlx-4bit;do
  ln -s "$hub/models--mlx-community--$name/snapshots/"* "$base/models/$name"
done
if test "$stt" = whisper-small-mlx; then
  ditto "$hub/models--openai--whisper-tiny" "$base/home/.cache/huggingface/hub/models--openai--whisper-tiny"
fi
openssl rand 32 > "$base/master"
export CARGO_TARGET_DIR="$base/build"
cargo build --locked --offline -p penelope-cli -p penelope-ops -p penelope-companion --features penelope-companion/host
cp "$CARGO_TARGET_DIR/debug/penelope" "$base/bin/penelope-v2"
cp "$CARGO_TARGET_DIR/debug/penelope-companion" "$base/bin/"
cp "$CARGO_TARGET_DIR/debug/penelope-admin" "$base/bin/"
cp scripts/v2/{service.py,surface.py,migrate.py,import.sql,migration,models.py,qwen.py,captions.py,telegram.py,transfer.py,credentials.py,volume.py,port.py,parity.py,preserve.py,finish.py,cli_probe.py,youtube.md} "$base/"
chmod 700 "$base"/{service.py,migration,transfer.py}
swiftc scripts/v2/pair.swift -o "$base/bin/pair-v2"
"$base/bin/penelope-v2" --home "$root" v2-init --json
sed "s/whisper-small-mlx/$stt/g" scripts/v2/configuration-exemple.toml > "$root/config/config.toml"
cd "$ui"
export CARGO_TARGET_DIR="$base/ui-build"
tools/native.sh mac
"$HOME/.cargo/bin/dx" build --platform web --no-default-features --features web --locked
ditto "$CARGO_TARGET_DIR/dx/penelope-ui/debug/web/public" "$base/web"
# Le binaire du shell Apple porte le même nom que celui du bureau.
cargo build --locked --offline --features desktop
UI_BUILD="$CARGO_TARGET_DIR/debug" tools/install-v2.sh
