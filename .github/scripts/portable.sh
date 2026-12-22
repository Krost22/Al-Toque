#!/usr/bin/env bash
# Arma el paquete portable de un sistema:
#
#   portable.sh <rid> <versión> <carpeta de los programas> <carpeta de salida>
#
# El nombre y lo que lleva dentro son los que buscan las copias ya instaladas, desde la 0.2: no se pueden cambiar.
set -euo pipefail
rid=$1 version=$2 programs=$3
mkdir -p "$4"
name=$(cd "$4" && pwd)/AlToque-$version-$rid
stage=$(mktemp -d)
case $rid in
  win-*)
    cp "$programs/AlToque.exe" "$stage/"
    touch "$stage/portable.flag"
    (cd "$stage" && python -m zipfile -c "$(cygpath -m "$name-portable.zip")" AlToque.exe portable.flag)
    ;;
  linux-*)
    mkdir "$stage/AlToque"
    cp "$programs/AlToque" "$programs/libaltoque_app.so" "$stage/AlToque/"
    cp crates/altoque-app/icons/icon.png "$stage/AlToque/altoque.png"
    touch "$stage/AlToque/portable.flag"
    tar -C "$stage" --owner=0 --group=0 -czf "$name-portable.tar.gz" AlToque
    ;;
  osx-*)
    cp -R "$programs/Al Toque.app" "$stage/"
    # Firma ad hoc: macOS la abre con «clic derecho → Abrir» en lugar de decir que está dañada.
    codesign --force --deep --sign - "$stage/Al Toque.app"
    ditto -c -k --keepParent "$stage/Al Toque.app" "$name.zip"
    ;;
esac
