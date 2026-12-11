#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

echo "Building isle (--release, native CPU optimizations)..."
RUSTFLAGS="${RUSTFLAGS:--C target-cpu=native}" cargo build --release --manifest-path "$ROOT_DIR/Cargo.toml"

install -Dm755 "$ROOT_DIR/target/release/isle" "$HOME/.local/bin/isle"
install -Dm644 "$ROOT_DIR/packaging/isle.service" "$HOME/.config/systemd/user/isle.service"

systemctl --user daemon-reload
echo ""
echo "Instalado en ~/.local/bin/isle y ~/.config/systemd/user/isle.service"
echo "Para activarlo al inicio de sesión ejecuta:"
echo "  systemctl --user enable --now isle.service"
