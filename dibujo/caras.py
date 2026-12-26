"""Escribe para la app dónde van los ojos y la boca de cada personaje. python caras.py capas destino.js
De quien no esté en capas se conserva lo que ya hay escrito."""
import json, re, sys, pathlib
src, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]); sys.path.insert(0, str(pathlib.Path(__file__).parent)); import personajes
num = lambda v, d=2: float(f'{v:.{d}f}')
rows, before = [], dict(re.findall(r'^  (\w+): (.*)$', out.read_text(encoding='utf-8'), re.M)) if out.exists() else {}
for name in personajes.ALL:
    if name in before and not (src / f'{name}.json').exists():
        rows.append(f'  {name}: {before[name]}'); continue
    marks = json.load(open(src / f'{name}.json')); eyes = [m for m in marks if m['kind'] == 'eye']; mouth = next((m for m in marks if m['kind'] == 'mouth'), None); eyes.sort(key=lambda m: m['at'][4])
    face = dict(eyes=[[num(v) for v in m['at']] for m in eyes], rx=num(eyes[0]['rx']), ry=num(eyes[0]['ry']))
    for k in ('glow', 'ink', 'lid'):
        if k in eyes[0]: face[k] = eyes[0][k]
    if mouth and not mouth.get('none'):
        face['mouth'] = [num(v) for v in mouth['at']]; face['w'] = num(mouth['w'])
        if 'ink' in mouth: face['mouthInk'] = mouth['ink']
        if 'line' in mouth:
            pts = [mouth['line'][0]]
            for p in mouth['line'][1:]:
                if abs(p[0] - pts[-1][0]) + abs(p[1] - pts[-1][1]) > .9: pts.append(p)
            pts[-1] = mouth['line'][-1]; face['line'] = 'M' + 'L'.join(f'{p[0]:.1f} {p[1]:.1f}' for p in pts)
    rows.append(f"  {name}: " + json.dumps(face, ensure_ascii=False, separators=(', ', ': ')).replace('"', "'") + ',')
text = re.sub(r"'(\w+)': ", r'\1: ', '\n'.join(rows)); text = re.sub(r'(\d)\.0\b(?=[,\]])', r'\1', text)
out.write_text('// Lo escribe dibujo/caras.py: no se edita a mano. De cada personaje, el marco de los ojos y de la boca (una matriz de SVG, en una\n// caja de 100 y con la inclinación de la cara) y su tamaño dentro de ese marco.\n\nexport const FACES = {\n' + text + '\n};\n', encoding='utf-8')
