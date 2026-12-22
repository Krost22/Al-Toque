"""Ensaya la actualización automática de una copia portable, de principio a fin y sin nadie delante.

    python tests/actualizar.py <programa> <paquete> <versión>

`programa` es el AlToque de una copia que alguien descomprimió, compilado sin optimizar para que acepte otro sitio donde buscar
versiones; `paquete`, lo que se publicaría con esa versión más nueva. Un GitHub de mentira la ofrece: la app la encuentra, la
descarga, la instala al cerrarse y vuelve a abrirse siendo la nueva, con la misma identidad.
"""

import hashlib
import http.server
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import threading
import time

program, package, version = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve(), sys.argv[3]
content = package.read_bytes()


class GitHub(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/latest":
            asset = {"name": package.name, "size": len(content), "digest": "sha256:" + hashlib.sha256(content).hexdigest()}
            asset["browser_download_url"] = f"{address}/{package.name}"
            body = json.dumps({"tag_name": f"v{version}", "assets": [asset]}).encode()
        elif self.path == f"/{package.name}":
            body = content
        else:
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


github = http.server.ThreadingHTTPServer(("127.0.0.1", 0), GitHub)
address = f"http://127.0.0.1:{github.server_port}"
threading.Thread(target=github.serve_forever, daemon=True).start()

home = pathlib.Path(tempfile.mkdtemp(prefix="altoque-ensayo-"))
log = home / "logs" / "altoque.log"
environment = {**os.environ, "ALTOQUE_HOME": str(home), "ALTOQUE_VERSIONES": f"{address}/latest", "ALTOQUE_SOLO_AQUI": "1"}


def said():
    return log.read_text("utf-8", "replace") if log.exists() else ""


def until(what, condition, seconds):
    limit = time.monotonic() + seconds
    while not (found := condition()):
        if time.monotonic() > limit:
            sys.exit(f"No pasó a tiempo: {what}\n\n{said()}")
        time.sleep(0.2)
    print(f"  {what}", flush=True)
    return found


def is_version():
    printed = subprocess.run([program, "--version"], capture_output=True, timeout=30).stdout.decode("utf-8", "replace")
    return re.findall(r"Al Toque (\S+)", printed)


def open_and_wait(count):
    app = subprocess.Popen([program, "--background"], env=environment)
    until("abre y atiende", lambda: said().count("Escuchando en el puerto") >= count, 60)
    return app


def leave(app):
    subprocess.run([program, "quit"], env=environment, timeout=30, check=True)
    until("se cierra", lambda: app.poll() is not None, 30)


before = is_version()
app = open_and_wait(1)
# Espera un minuto y medio antes de buscar, para no estorbar al encender el equipo.
until(f"encuentra la {version} y la descarga", lambda: f"La versión {version} está lista" in said(), 150)
assert is_version() == before, "se cambió antes de tiempo"
leave(app)
until(f"al cerrarse queda la {version}", lambda: is_version() == [version], 30)
app = open_and_wait(2)
opened = re.findall(r"Al Toque (\S+) · equipo (\S+)( \(identidad nueva\))?", said())
leave(app)
assert [o[0] for o in opened] == [*before, version], opened
assert opened[0][1] == opened[1][1] and not opened[1][2], f"cambió la identidad: {opened}"
print(f"De la {before[0]} a la {version}, con la misma identidad.")
