#!/usr/bin/env bash
# Compila dos versiones de la app, las empaqueta como al publicar y ensaya que una copia pase sola de la primera a la segunda.
set -euo pipefail
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) rid=linux-x64 ;;
  Linux-aarch64) rid=linux-arm64 ;;
  Darwin-arm64) rid=osx-arm64 ;;
  Darwin-x86_64) rid=osx-x64 ;;
  *) rid=win-x64 ;;
esac
work=$(mktemp -d)
target=${CARGO_TARGET_DIR:-target}/debug
for version in 1.0.0 2.0.0; do
  export ALTOQUE_VERSION=$version
  mkdir "$work/$version"
  case $rid in
    linux-*)
      cargo rustc -p altoque-app --lib --crate-type cdylib
      cargo build -p altoque-launcher
      cp "$target/altoque-launcher" "$work/$version/AlToque"
      cp "$target/libaltoque_app.so" "$work/$version/"
      ;;
    osx-*)
      cargo build -p altoque-app
      .github/scripts/macos-app.sh "$target/AlToque" $version "$work/$version"
      ;;
    win-*)
      cargo build -p altoque-app
      cp "$target/AlToque.exe" "$work/$version/"
      ;;
  esac
  .github/scripts/portable.sh $rid $version "$work/$version" "$work/publicado"
done

# Como lo hace una persona: descomprime la primera y la abre.
copy=$work/copia
mkdir "$copy"
cd "$work"
case $rid in
  linux-*)
    tar -xzf publicado/AlToque-1.0.0-$rid-portable.tar.gz -C copia
    run=(xvfb-run -a python3) program=$copy/AlToque/AlToque package=publicado/AlToque-2.0.0-$rid-portable.tar.gz
    ;;
  osx-*)
    ditto -x -k publicado/AlToque-1.0.0-$rid.zip copia
    run=(python3) program="$copy/Al Toque.app/Contents/MacOS/AlToque" package=publicado/AlToque-2.0.0-$rid.zip
    ;;
  win-*)
    python -m zipfile -e publicado/AlToque-1.0.0-$rid-portable.zip copia
    run=(python) program=$copy/AlToque.exe package=publicado/AlToque-2.0.0-$rid-portable.zip
    ;;
esac
PYTHONUTF8=1 "${run[@]}" "$OLDPWD/tests/actualizar.py" "$program" "$package" 2.0.0
rm -rf "$work"
