#!/usr/bin/env bash
# Arma el APK sin Gradle: el programa en Rust para cada procesador y, con las herramientas del SDK, lo demás.
#
#   android/build.sh <versión> <número> <salida.apk> [abi…]
#
# Hacen falta ANDROID_HOME (platforms y build-tools), ANDROID_NDK_HOME, JAVA_HOME (17 o más) y, en Rust, los targets de
# Android. Cada APK se instala encima del anterior si su número es mayor y lleva la misma firma: la llave va en ALTOQUE_KEYSTORE,
# ALTOQUE_KEYSTORE_PASSWORD y ALTOQUE_KEY_ALIAS. Sin ellas se firma con una de desarrollo.
# Con ALTOQUE_DEV=1 sale más rápido, sin optimizar y con la página a la vista de las herramientas de Chrome.
set -euo pipefail

version=$1 number=$2 out=$3
shift 3
abis=("$@")
[ ${#abis[@]} -gt 0 ] || abis=(arm64-v8a armeabi-v7a x86_64)
api=30 target_api=36

root=$(cd "$(dirname "$0")/.." && pwd)
work=${CARGO_TARGET_DIR:-$root/target}/android
exe='' cmd='' host=linux-x86_64
case "$(uname -s)" in
  MINGW* | MSYS*) exe=.exe cmd=.cmd host=windows-x86_64 ;;
  Darwin) host=darwin-x86_64 ;;
esac
clang=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host/bin
tools=$(ls -d "$ANDROID_HOME"/build-tools/"$target_api".* | sort -V | tail -1)
platform=$ANDROID_HOME/platforms/android-$target_api/android.jar
java=$JAVA_HOME/bin

rm -rf "$work"
mkdir -p "$work/classes" "$work/dex" "$(dirname "$out")"

# ── El programa ───────────────────────────────────────────────────────────────
profile=release flags=(--release) debuggable=()
if [ "${ALTOQUE_DEV:-}" = 1 ]; then profile=debug flags=() debuggable=(--debug-mode); fi
export ALTOQUE_VERSION=$version
for abi in "${abis[@]}"; do
  case $abi in
    arm64-v8a) target=aarch64-linux-android prefix=$target ;;
    armeabi-v7a) target=armv7-linux-androideabi prefix=armv7a-linux-androideabi ;;
    x86_64) target=x86_64-linux-android prefix=$target ;;
    *) echo "No conozco el procesador $abi" >&2 && exit 1 ;;
  esac
  name=${target//-/_}
  export "CC_$name=$clang/$prefix$api-clang$cmd" "AR_$name=$clang/llvm-ar$exe"
  export "CARGO_TARGET_${name^^}_LINKER=$clang/$prefix$api-clang$cmd"
  # Los teléfonos nuevos usan páginas de memoria de 16 KB.
  export "CARGO_TARGET_${name^^}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384"
  (cd "$root" && cargo build -p altoque-android --lib "${flags[@]}" --target "$target")
  mkdir -p "$work/lib/$abi"
  cp "$work/../$target/$profile/libaltoque.so" "$work/lib/$abi/"
  [ "$profile" = release ] || "$clang/llvm-strip$exe" --strip-debug "$work/lib/$abi/libaltoque.so"
done

# ── Lo de Android ─────────────────────────────────────────────────────────────
"$tools/aapt2$exe" compile --dir "$root/android/res" -o "$work/res.zip"
"$tools/aapt2$exe" link "$work/res.zip" -I "$platform" --manifest "$root/android/AndroidManifest.xml" --java "$work/gen" \
  --min-sdk-version $api --target-sdk-version $target_api --version-code "$number" --version-name "$version" \
  "${debuggable[@]}" -o "$work/altoque.apk"
find "$root/android/java" "$work/gen" -name '*.java' -print0 |
  xargs -0 "$java/javac$exe" --release 17 -encoding UTF-8 -Xlint:all,-options,-serial,-classfile -classpath "$platform" -d "$work/classes"
find "$work/classes" -name '*.class' -print0 |
  xargs -0 "$java/java$exe" -cp "$tools/lib/d8.jar" com.android.tools.r8.D8 --release --min-api $api --lib "$platform" --output "$work/dex"
"$java/jar$exe" --update --file "$work/altoque.apk" -C "$work/dex" classes.dex -C "$work" lib
"$tools/zipalign$exe" -f -P 16 4 "$work/altoque.apk" "$work/alineado.apk"

# ── La firma ──────────────────────────────────────────────────────────────────
if [ -z "${ALTOQUE_KEYSTORE:-}" ]; then
  echo "Sin la llave de siempre: este APK no se instala encima de los publicados." >&2
  ALTOQUE_KEYSTORE=$work/../desarrollo.jks ALTOQUE_KEY_ALIAS=altoque
  export ALTOQUE_KEYSTORE_PASSWORD=desarrollo
  [ -f "$ALTOQUE_KEYSTORE" ] || "$java/keytool$exe" -genkeypair -keystore "$ALTOQUE_KEYSTORE" -storepass desarrollo -alias altoque \
    -keyalg EC -validity 10000 -dname "CN=Al Toque (desarrollo)"
fi
"$java/java$exe" -jar "$tools/lib/apksigner.jar" sign --ks "$ALTOQUE_KEYSTORE" --ks-key-alias "${ALTOQUE_KEY_ALIAS:-altoque}" \
  --ks-pass env:ALTOQUE_KEYSTORE_PASSWORD --out "$out" "$work/alineado.apk"
echo "$out: $(($(wc -c <"$out") / 1024)) KB"
