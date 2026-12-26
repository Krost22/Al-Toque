#!/bin/bash
# Vuelve a dibujar los personajes en ui/comun: todos, o los que se digan (dibujo/todo.sh gato zorro). Necesita Python 3.13 con
# bpy (Blender), numpy, scipy, scikit-image, opencv-python-headless y pillow; $PYTHON dice cuál usar.
set -euo pipefail
cd "$(dirname "$0")"
python=${PYTHON:-python3} layers=${CAPAS:-capas}
"$python" estudio.py "$layers" 1024 "$@"
"$python" -W ignore estilos.py "$layers" ../ui/comun/personajes 240 "$@"
"$python" caras.py "$layers" ../ui/comun/caras.js
