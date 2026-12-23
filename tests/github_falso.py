"""Un GitHub de mentira para las copias que solo saben buscar versiones en el de verdad, como la 0.2.2.

    python tests/github_falso.py <certificado.pem> <llave.pem> <versión> <carpeta de lo que se publicaría>

Es un proxy HTTPS (se le indica a la app con HTTPS_PROXY) que atiende él mismo a github.com y api.github.com, con un certificado en
el que confíe el equipo. A lo demás dice que no: nada sale a internet. Al empezar escribe en qué puerto está.
"""

import hashlib
import json
import pathlib
import socketserver
import ssl
import sys

certificate, key, version, folder = sys.argv[1:]
files = {file.name: file for file in pathlib.Path(folder).iterdir() if file.is_file()}
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(certificate, key)


def asset(name, file):
    return {
        "name": name,
        "size": file.stat().st_size,
        "digest": "sha256:" + hashlib.sha256(file.read_bytes()).hexdigest(),
        "content_type": "application/octet-stream",
        "url": f"https://api.github.com/descargas/{name}",
        "browser_download_url": f"https://github.com/descargas/{name}",
    }


release = {
    "tag_name": f"v{version}",
    "name": f"Al Toque {version}",
    "draft": False,
    "prerelease": False,
    "published_at": "2026-01-01T00:00:00Z",
    "assets": [asset(name, file) for name, file in files.items()],
}


def answer(path):
    path = path.split("?")[0]
    if path.endswith("/releases/latest"):
        return json.dumps(release).encode()
    if path.endswith("/releases"):
        return json.dumps([release]).encode()
    file = files.get(path.removeprefix("/descargas/"))
    return file and file.read_bytes()


def next_request(reader):
    """La primera línea de una petición, o nada si ya no hay más. Las cabeceras se leen y se tiran."""
    first = reader.readline().decode("latin-1").split()
    while reader.readline().strip():
        pass
    return first


class Proxy(socketserver.StreamRequestHandler):
    def handle(self):
        method, host, *_ = next_request(self.rfile) or ("", "")
        if method != "CONNECT" or host not in ("github.com:443", "api.github.com:443"):
            return self.wfile.write(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
        self.wfile.write(b"HTTP/1.1 200 OK\r\n\r\n")
        try:
            with context.wrap_socket(self.connection, server_side=True) as secure, secure.makefile("rb") as reader:
                while asked := next_request(reader):
                    body = answer(asked[1])
                    print(host, asked[1], "sí" if body else "no", flush=True)
                    status = "200 OK" if body else "404 Not Found"
                    secure.sendall(f"HTTP/1.1 {status}\r\nContent-Length: {len(body or b'')}\r\n\r\n".encode() + (body or b""))
        except OSError as error:
            print(host, error, flush=True)


class Server(socketserver.ThreadingTCPServer):
    daemon_threads = True


with Server(("127.0.0.1", 0), Proxy) as server:
    print("puerto", server.server_address[1], flush=True)
    server.serve_forever()
