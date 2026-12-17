#!/usr/bin/env bash
# Собирает и запускает Shadow Server на Linux (Ubuntu/Debian). Запускать из корня репозитория: bash setup-linux.sh
set -e
DIR="$HOME/shadow-server"

if ! command -v cargo >/dev/null 2>&1; then
  echo "[setup] Ставлю Rust…"
  sudo apt-get update -y && sudo apt-get install -y build-essential pkg-config curl tar
  curl https://sh.rustup.rs -sSf | sh -s -- -y
fi
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

echo "[setup] Собираю shadow-server (первый раз 2–5 минут)…"
(cd launcher-core && cargo build --release --bin shadow_server)

mkdir -p "$DIR"
cp launcher-core/target/release/shadow_server "$DIR/shadow-server"
chmod +x "$DIR/shadow-server"
[ -f "$DIR/shadow-server.json" ] || cp server-example/shadow-server.json "$DIR/shadow-server.json"

echo "[setup] Бинарник и конфигурация готовы: $DIR"
echo "[setup] Перед запуском откройте $DIR/shadow-server.json и сами установите accept_eula=true, только если принимаете https://aka.ms/MinecraftEULA."
echo "[setup] Затем: cd $DIR && ./shadow-server"
echo "[setup] Проверьте ram_mb: значение 6144 требует 6 ГБ только для Java-сервера."
