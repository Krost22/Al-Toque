"""Modelar con distancias: cada pieza es una función que dice a qué distancia está su superficie. x a la derecha, y arriba, z hacia
quien mira. Unir dos piezas con «smin» las funde como barro."""
import numpy as np
from skimage.measure import marching_cubes

F = np.float32

def tr(p, c): return (p[0] - F(c[0]), p[1] - F(c[1]), p[2] - F(c[2]))
def rot(p, axis, deg, at=(0, 0, 0)):
    """La pieza girada `deg` grados alrededor de un eje que pasa por `at`."""
    a = np.deg2rad(F(-deg)); c, s = F(np.cos(a)), F(np.sin(a)); x, y, z = tr(p, at)
    if axis == 'z': x, y = c * x - s * y, s * x + c * y
    elif axis == 'x': y, z = c * y - s * z, s * y + c * z
    else: z, x = c * z - s * x, s * z + c * x
    return (x + F(at[0]), y + F(at[1]), z + F(at[2]))
def mir(p): return (np.abs(p[0]), p[1], p[2])
def ln(*v): return np.sqrt(sum(a * a for a in v))
def ell(p, c, r):
    x, y, z = tr(p, c); r = [F(v) for v in ((r,) * 3 if np.isscalar(r) else r)]
    k0 = ln(x / r[0], y / r[1], z / r[2]); k1 = ln(x / r[0]**2, y / r[1]**2, z / r[2]**2) + F(1e-6)
    return k0 * (k0 - 1) / k1
def sph(p, c, r): return ln(*tr(p, c)) - F(r)
def cone(p, a, b, ra, rb=None, flat=1.0):
    """La envoltura de dos bolas, `a` y `b`: los lados salen rectos y sin bulto en la punta. `flat` aplasta en z."""
    rb = ra if rb is None else rb; a, b = np.array(a, float), np.array(b, float); q = tr(p, a); q = (q[0], q[1], q[2] * F(flat)); d = (b - a) * (1, 1, flat)
    l2 = float(d @ d); rr = ra - rb; a2 = max(l2 - rr * rr, 1e-6); d = d.astype(F); y = q[0] * d[0] + q[1] * d[1] + q[2] * d[2]; z = y - F(l2)
    x2 = sum((v * F(l2) - w * y) ** 2 for v, w in zip(q, d)); k = F(np.sign(rr) * rr * rr) * x2; y2, z2 = y * y * F(l2), z * z * F(l2)
    side = (np.sqrt(x2 * F(a2 / l2)) + y * F(rr)) / F(l2) - F(ra)
    out = np.where(np.sign(z) * F(a2) * z2 > k, np.sqrt(x2 + z2) / F(l2) - F(rb), np.where(np.sign(y) * F(a2) * y2 < k, np.sqrt(x2 + y2) / F(l2) - F(ra), side))
    return out.astype(F) / F(max(1, flat) ** .5)
def rbox(p, c, half, r):
    x, y, z = tr(p, c); q = [np.abs(v) - F(h - r) for v, h in zip((x, y, z), half)]
    return ln(*[np.maximum(v, 0) for v in q]) + np.minimum(np.maximum(q[0], np.maximum(q[1], q[2])), 0) - F(r)
def torus(p, c, R, r, flat=1.0):
    """Un aro tumbado (alrededor del eje y)."""
    x, y, z = tr(p, c); return ln(ln(x, z) - F(R), y / F(flat)) * F(min(1, flat)) - F(r)
def cyl(p, c, r, half, axis='x', round_=.03):
    x, y, z = tr(p, c)
    if axis == 'x': a, u, v = x, y, z
    elif axis == 'y': a, u, v = y, x, z
    else: a, u, v = z, x, y
    d1, d2 = ln(u, v) - F(r - round_), np.abs(a) - F(half - round_)
    return ln(np.maximum(d1, 0), np.maximum(d2, 0)) + np.minimum(np.maximum(d1, d2), 0) - F(round_)
def smin(a, b, k): h = np.clip(F(.5) + F(.5) * (b - a) / F(k), 0, 1); return b + (a - b) * h - F(k) * h * (1 - h)
def smax(a, b, k): return -smin(-a, -b, k)
SHARP = False
def step(a, b, v):
    if SHARP: return (v > F((a + b) / 2)).astype(F) if b >= a else (v < F((a + b) / 2)).astype(F)
    t = np.clip((v - F(a)) / F(b - a), 0, 1)
    return t * t * (3 - 2 * t)
def line2(x, y, pts):
    """Distancia, de frente, a una línea de varios puntos."""
    out = None
    for (ax, ay), (bx, by) in zip(pts, pts[1:]):
        dx, dy = bx - ax, by - ay; h = np.clip(((x - F(ax)) * F(dx) + (y - F(ay)) * F(dy)) / F(dx * dx + dy * dy + 1e-9), 0, 1)
        d = ln(x - F(ax) - F(dx) * h, y - F(ay) - F(dy) * h); out = d if out is None else np.minimum(out, d)
    return out
def curve(a, b, c, n=16): return [tuple((1 - t)**2 * np.array(a) + 2 * t * (1 - t) * np.array(b) + t * t * np.array(c)) for t in np.linspace(0, 1, n)]

def at(f, x, y, z=2.6):
    """Dónde toca la superficie una línea que viene de frente por (x, y), y hacia dónde mira ahí."""
    one = lambda a, b, c: float(f((np.full(1, a, F), np.full(1, b, F), np.full(1, c, F)))[0])
    for _ in range(400):
        d = one(x, y, z)
        if d < 5e-4: break
        z -= d * .7
    e = 2e-3; g = np.array([one(x + e, y, z) - one(x - e, y, z), one(x, y + e, z) - one(x, y - e, z), one(x, y, z + e) - one(x, y, z - e)])
    return np.array([x, y, z]), g / np.linalg.norm(g)
def on(p, place, r, sink=0.0, turn=0.0, up=(0, 1, 0)):
    """Una lenteja pegada a la superficie: `place` viene de `at`."""
    c, n = place; u = np.cross(up, n); u /= np.linalg.norm(u); v = np.cross(n, u); a = np.deg2rad(turn)
    u, v = u * np.cos(a) + v * np.sin(a), v * np.cos(a) - u * np.sin(a); q = tr(p, c - n * sink)
    dot = lambda w: q[0] * F(w[0]) + q[1] * F(w[1]) + q[2] * F(w[2])
    return ell((dot(u), dot(v), dot(n)), (0, 0, 0), r)

def rgb(h): return np.array([int(h[i:i + 2], 16) / 255 for i in (1, 3, 5)], F)
def paint(base, *coats):
    """Color por punto: `coats` son (color, función que dice cuánto, de 0 a 1)."""
    def color(p):
        out = np.broadcast_to(rgb(base), p[0].shape + (3,)).copy()
        for c, how in coats:
            m = np.clip(how(p), 0, 1)[..., None]; out = out * (1 - m) + rgb(c) * m
        return out
    return color

class Part:
    def __init__(self, sdf, color, mat='vinyl', box=((-1.7, 1.7), (-1.9, 1.9), (-1.2, 1.6)), h=.016):
        self.sdf, self.color, self.mat, self.box, self.h = sdf, color if callable(color) else paint(color), mat, box, h
    fur = True
    def mesh(self):
        axes = [np.arange(a, b + self.h, self.h, dtype=F) for a, b in self.box]
        # Primero en grueso, para no calcular donde no hay nada.
        s = 6; coarse = np.meshgrid(*[a[::s] for a in axes], indexing='ij', sparse=True); d = self.sdf(tuple(coarse))
        near = np.argwhere(np.abs(np.broadcast_to(d, [len(a[::s]) for a in axes])) < self.h * s * 1.9)
        if not len(near): raise ValueError('pieza vacía')
        lo, hi = near.min(0) * s - 2 * s, near.max(0) * s + 3 * s
        axes = [a[max(0, l):h] for a, l, h in zip(axes, lo, hi)]
        g = np.meshgrid(*axes, indexing='ij', sparse=True); vol = np.broadcast_to(self.sdf(tuple(g)), [len(a) for a in axes]).astype(F)
        v, f, n, _ = marching_cubes(vol, 0.0, spacing=(self.h,) * 3); v = v.astype(F) + np.array([a[0] for a in axes], F)
        # Los puntos se pegan a la superficie exacta, y la luz usa su inclinación de verdad.
        e = F(self.h * .5); P = lambda q: (q[:, 0], q[:, 1], q[:, 2])
        for _ in range(2):
            grad = np.stack([self.sdf(P(v + e * np.eye(3, dtype=F)[i])) - self.sdf(P(v - e * np.eye(3, dtype=F)[i])) for i in range(3)], 1) / (2 * e)
            size = np.linalg.norm(grad, axis=1, keepdims=True) + 1e-6
            v = v - np.clip(self.sdf(P(v))[:, None] / size, -self.h, self.h) * grad / size
        grad = grad / size
        tri = v[f]; face = np.cross(tri[:, 1] - tri[:, 0], tri[:, 2] - tri[:, 0])
        if (face * grad[f[:, 0]]).sum() < 0: f = f[:, ::-1]
        return v, f, grad, np.clip(self.color(P(v)), 0, 1)
