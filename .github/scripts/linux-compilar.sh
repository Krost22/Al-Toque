#!/usr/bin/env bash
# Compila los programas de Linux en el sistema más antiguo que se admite, para que abran en ese y en los más nuevos:
#
#   docker run --rm -v "$PWD":/repo -w /repo -e ALTOQUE_VERSION ubuntu:22.04 .github/scripts/linux-compilar.sh <carpeta>
set -euo pipefail
out=$1

if [ "$(id -u)" = 0 ]; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -q
  apt-get install -y -q --no-install-recommends build-essential ca-certificates curl libwebkit2gtk-4.1-dev musl-tools pkg-config
fi
command -v cargo > /dev/null || {
  curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "${RUSTUP_TOOLCHAIN:-stable}"
  . "$HOME/.cargo/env"
}
musl=$(uname -m)-unknown-linux-musl
rustup target add "$musl"
target=${CARGO_TARGET_DIR:-target}

# La app va en una biblioteca y «AlToque» solo la abre: así, si al sistema le falta WebKitGTK, puede explicarlo.
cargo rustc --release -p altoque-app --lib --crate-type cdylib
cargo build --release -p altoque-launcher
# El servidor no necesita nada del sistema: el mismo programa sirve en cualquier Linux.
cargo build --release -p altoque-server --target "$musl"

mkdir -p "$out"
cp "$target/release/altoque-launcher" "$out/AlToque"
cp "$target/release/libaltoque_app.so" "$target/$musl/release/altoque-servidor" "$out/"
if ldd "$out/AlToque" | grep -i webkit; then
  echo "AlToque no debe depender de WebKitGTK: es quien avisa cuando falta." >&2
  exit 1
fi
