#!/usr/bin/env bash
# Instala el servidor como servicio de systemd en este equipo, comprueba que atiende, que vuelve solo si se cae y que conserva
# lo suyo, y lo quita.
#
#   sudo .github/scripts/servicio.sh <altoque-servidor>
set -euo pipefail
url=http://localhost:45833
fail() {
  echo "$1" >&2
  journalctl -u altoque-servidor --no-pager | tail -30 >&2
  exit 1
}
# El servidor contesta y todavía se llama como se le puso.
answers() {
  local said
  for _ in $(seq 50); do
    if said=$(curl -fsS --max-time 2 $url/api/hub 2> /dev/null); then
      grep -q "\"name\":\"$1\"" <<< "$said" || fail "Contestó otra cosa: $said"
      return
    fi
    sleep 0.3
  done
  fail "No contesta."
}
set_up() {
  curl -fsS -o /dev/null -H 'x-altoque: 1' -H 'content-type: application/json' $url/api/admin/setup \
    -d "{\"name\":\"$1\",\"password\":\"una clave larga\"}"
}

"$1" instalar
systemctl is-enabled altoque-servidor
answers "Al Toque"
[ "$(ps -o user= -p "$(systemctl show --property MainPID --value altoque-servidor)")" = altoque ] || fail "Debe correr con su propia cuenta."
set_up Taller
answers Taller

systemctl kill --signal KILL altoque-servidor
sleep 3
answers Taller
# Instalar otra vez encima es como se repara.
"$1" instalar
answers Taller
# Con la contraseña puesta nadie más lo configura; al olvidarla, sí.
if set_up Otro 2> /dev/null; then fail "Se dejó configurar dos veces."; fi
/opt/altoque-servidor/altoque-servidor clave
set_up Oficina
answers Oficina

/opt/altoque-servidor/altoque-servidor desinstalar
if systemctl is-active altoque-servidor; then fail "Sigue en marcha."; fi
[ ! -e /opt/altoque-servidor ] || fail "Quedó el programa."
grep -q Oficina /var/lib/altoque-servidor/servidor.json || fail "Se perdieron los datos."
echo "El servicio se instala, se levanta solo, conserva lo suyo y se quita sin borrar los datos."
