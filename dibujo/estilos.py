"""Convierte las capas de cada modelo en un dibujo de cómic: color plano, una sombra, contorno gordo y borde de pegatina.
python estilos.py capas salida lado personaje…"""
import sys, pathlib, io
import numpy as np, cv2
from scipy.ndimage import distance_transform_edt as far, gaussian_filter as blur
from skimage.measure import label
from PIL import Image
sys.path.insert(0, str(pathlib.Path(__file__).parent))
import formas, personajes
formas.SHARP = True

def read(path): im = cv2.imread(str(path), cv2.IMREAD_UNCHANGED).astype(np.float32) / 65535; return im[..., [2, 1, 0, 3]] if im.ndim == 3 and im.shape[2] == 4 else im
class Layers:
    def __init__(self, src, name):
        g = lambda k: read(f'{src}/{name}-{k}.png'); ident = g('pieza'); self.alpha = ident[..., 3] > .5; self.id = np.where(self.alpha, np.rint(ident[..., 0] * 64).astype(int), 0); self.mat = np.rint(ident[..., 1] * 16).astype(int)
        self.normal = g('normal')[..., :3] * 2 - 1; self.depth = np.where(self.alpha, g('fondo')[..., 0] * 10, 20); self.hard = g('luz')[..., 0]
        q = (g('punto')[..., :3] - .5) * 4; self.color = np.zeros(self.id.shape + (3,), np.float32); parts = personajes.who(name)['parts']
        for i, part in enumerate(parts, 1):
            m = self.id == i
            if m.any(): x, y, z = q[m][:, 0], q[m][:, 1], q[m][:, 2]; self.color[m] = part.color((x, z, -y))
        self.kind = [''] + [p.mat for p in parts]; self.n = self.id.shape[1] / 1.12; self.gill = 2 if name == 'ajolote' else 0
    def of(self, *kinds): return np.isin(self.id, [i for i, k in enumerate(self.kind) if k in kinds])
def hexa(h): return np.array([int(h[i:i + 2], 16) / 255 for i in (1, 3, 5)], np.float32)
def over(base, color, m): m = m[..., None].astype(np.float32) if m.ndim == 2 else m; return base * (1 - m) + color * m
def shift(c, light, sat=1.0, tint=None, k=0.0):
    """Más claro o más oscuro sin que se ensucie el color."""
    g = c @ np.array([.3, .59, .11], np.float32); out = (g[..., None] + (c - g[..., None]) * sat) * light
    return np.clip(out if tint is None else out * (1 - k) + tint * k, 0, 1)

def violet(c, k=1.0): return np.clip(c * (1 - k * (1 - np.float32([.80, .74, .93]))), 0, 1)
def comic(l):
    if l.gill:
        # Las branquias: un contorno liso, y los flecos quedan dibujados por dentro.
        r = int(9 * l.n / 512); g = l.id == l.gill; k = cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (2 * r + 1,) * 2); full = cv2.morphologyEx(g.astype(np.uint8), cv2.MORPH_CLOSE, k) > 0; full = blur(full.astype(np.float32), 3 * l.n / 512) > .5; new = full & ~l.alpha
        l.color[g] = l.color[g] * .35 + hexa('#FF7FA6') * .65; l.color[new] = hexa('#D9336F'); l.id[new] = l.gill; l.alpha = l.alpha | new; l.hard[new] = 1; l.depth[new] = l.depth[g].mean()
    u = l.n / 512; flat = l.of('light', 'glow'); eye = l.of('eye'); dark = (l.color @ np.array([.3, .59, .11], np.float32)) < .28
    shade = blur(l.hard, 1.2 * u) < .20; shade &= ~flat & ~eye & ~l.of('line'); c = l.color
    sh = np.where(dark[..., None], c * .62, violet(c)); out = np.where(shade[..., None], sh, c)
    # El brillo: una mancha limpia arriba a la izquierda.
    h = np.array([-.42, -.72, .55], np.float32); h /= np.linalg.norm(h); s = blur((l.normal @ h), 2 * u); gloss = (s > .972) & ~shade & ~flat & ~eye & l.of('vinyl', 'gloss', 'metal')
    out = np.where(gloss[..., None], over(out, np.float32(1), np.full(out.shape[:2], .62, np.float32)), out); out = np.where((l.of('glass') & (s > .93) & (s < .955))[..., None], out + .25, out)
    # El contorno: gordo por fuera, más fino por dentro. Los detalles pequeños no llevan.
    group = np.where(flat | l.of('line') | l.of('eye'), 0, l.id); edge = np.zeros(l.id.shape, bool); inner = np.zeros(l.id.shape, bool)
    for ax in (0, 1):
        a, b = l.alpha, np.roll(l.alpha, 1, ax); edge |= a != b
        ga, gb, da, db = group, np.roll(group, 1, ax), l.depth, np.roll(l.depth, 1, ax); inner |= a & b & (ga != gb) & (ga > 0) & (gb > 0); inner |= a & b & (np.abs(da - db) > .075) & ~l.of('wool') & (l.id != 1) & (np.roll(l.id, 1, ax) != 1)
    lab = label(cv2.dilate(inner.astype(np.uint8), np.ones((3, 3), np.uint8)) > 0); size = np.bincount(lab.ravel()); inner &= size[lab] > 260 * u
    ink = (far(~edge) < 5.2 * u) | (far(~inner) < 2.9 * u); line = l.of('line')
    inkc = shift(over(np.broadcast_to(hexa('#21182F'), out.shape), blur(l.color, (6 * u, 6 * u, 0)), np.full(out.shape[:2], .10, np.float32)), .92)
    out = np.where((line & ~ink)[..., None], shift(c, .55, 1.0), out); out = np.where(ink[..., None], inkc, out)
    body = l.alpha | (far(~l.alpha) < 5.2 * u); ring = far(~body) < 11 * u; out = np.where(body[..., None], out, 1.0); return out.astype(np.float32), ring.astype(np.float32)


def figure(l, side):
    """El dibujo recortado, con su borde blanco y la sombra que deja en la ficha (negra y transparente: sirve para cualquier color)."""
    rgb, a = comic(l); u = l.n / 512; dy, dx = int(7.5 * u), int(5.5 * u); under = np.zeros_like(a); under[dy:, dx:] = a[:-dy, :-dx]; under *= .34; alpha = a + under * (1 - a)
    pre = np.concatenate([rgb * a[..., None], alpha[..., None]], 2).astype(np.float32); out = cv2.resize(pre, (round(side * 1.12), round(side * 1.26)), interpolation=cv2.INTER_AREA); k = out[..., 3:]
    return np.concatenate([out[..., :3] / np.maximum(k, 1e-6), k], 2)
if __name__ == '__main__':
    src, out, side = sys.argv[1], pathlib.Path(sys.argv[2]), int(sys.argv[3]); out.mkdir(parents=True, exist_ok=True)
    for name in sys.argv[4:] or personajes.ALL:
        im = Image.fromarray((np.clip(figure(Layers(src, name), side), 0, 1) * 255 + .5).astype(np.uint8), 'RGBA'); im.save(out / f'{name}.webp', quality=86, alpha_quality=92, method=6)
