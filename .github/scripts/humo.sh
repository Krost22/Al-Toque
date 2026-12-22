#!/usr/bin/env bash
# Prueba de humo en Linux y macOS: abre la app de verdad, comprueba que atiende y que dibuja su panel, le saca una foto y la
# cierra desde la línea de comandos.
#
#   humo.sh <programa> <foto.png>
set -euo pipefail
program=$1 shot=$2
ALTOQUE_HOME=$(mktemp -d)
export ALTOQUE_HOME
log=$ALTOQUE_HOME/logs/altoque.log

fail() {
  echo "$1" >&2
  cat "$log" >&2 || true
  kill "$app" 2> /dev/null || true
  exit 1
}
says() {
  for _ in $(seq 120); do
    grep -q "$1" "$log" 2> /dev/null && return
    kill -0 "$app" 2> /dev/null || return 1
    sleep 0.5
  done
  return 1
}

"$program" &
app=$!
says "Escuchando en el puerto" || fail "La app no arrancó."
says "La interfaz está lista" || fail "El panel no se dibujó."
sleep 3
if [ "$(uname -s)" = Darwin ]; then screencapture -x "$shot"; else import -window root "$shot"; fi
"$program" quit || fail "La app no atiende a la línea de comandos."
for _ in $(seq 40); do
  kill -0 "$app" 2> /dev/null || break
  sleep 0.5
done
kill -0 "$app" 2> /dev/null && fail "La app no se cerró."
grep -E "Fallo interno|Se cayó" "$log" && fail "Algo falló por dentro."
cat "$log"
