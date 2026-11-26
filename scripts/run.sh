#!/usr/bin/env sh
set -eu
cd "$(dirname "$0")/.."
if [ ! -f .env ]; then
    python3 scripts/setup.py
fi
if [ -x target/release/coffee-chat ]; then
    exec ./target/release/coffee-chat
fi
if command -v cargo >/dev/null 2>&1; then
    exec cargo run --locked
fi
printf '%s\n' 'Instale Rust em https://rustup.rs ou compile a imagem com docker compose up --build.' >&2
exit 1
