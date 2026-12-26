"""Los personajes. Cada uno: sus piezas y cómo posa."""
import numpy as np
from formas import *

INK = '#231d24'
class Face:
    """Un ojo o la boca: dónde va sobre la cara y hacia dónde mira. No se modela: la app lo dibuja encima para poder moverlo."""
    def __init__(self, kind, place, turn=0, **how): self.kind, self.place, self.turn, self.how = kind, place, turn, how

def eyes(head, x, y, rx, ry, turn=0, **how):
    return [Face('eye', at(head, s * x, y), s * turn, rx=rx, ry=ry, **how) for s in (-1, 1)]
def mouth(head, x, y, w, pts=None, both=True, **how):
    """`w` es el ancho; `pts`, la línea en reposo dibujada de frente (la mitad derecha si `both`)."""
    if pts is not None:
        pts = [p for i, p in enumerate(pts) if not i or np.hypot(p[0] - pts[i - 1][0], p[1] - pts[i - 1][1]) > 1e-6]
        if both: pts = [(-a, b) for a, b in reversed(pts)] + [p for p in pts if p[0] > 1e-6 or p != pts[0]]
        pts = [at(head, *p)[0] for p in pts]
    return Face('mouth', at(head, x, y), 0, w=w, pts=pts, **how)
def near(c, r): return tuple((float(v) - r, float(v) + r) for v in c)
def drawn(base, pts, w, color, both=True, thick=.013, box=((-1, 1), (-1, 1), (0, 1.6)), h=.008):
    """Un cordón fino sobre la superficie, dibujado de frente."""
    def f(p):
        x = np.abs(p[0]) if both else p[0]
        return smax(smax(line2(x, p[1], pts) - F(w), np.abs(base(p)) - F(thick), .012), -p[2] + F(.1), .01)
    return Part(f, color, 'line', box, h)
def blob(x, y, rx, ry, soft=.5):
    """Una mancha suave (rubor), a los dos lados."""
    return lambda p: (1 - step(1 - soft, 1 + soft, ln((np.abs(p[0]) - F(x)) / F(rx), (p[1] - F(y)) / F(ry)))) * (p[2] > 0)

def gato():
    ear = lambda p: cone(p, (.52, .36, -.05), (.76, .93, -.09), .43, .13, 1.9)
    hollow = lambda p: cone(p, (.54, .39, .165), (.745, .85, .11), .285, .065, 1.6)
    def head(p):
        m = mir(p); d = ell(p, (0, 0, 0), (1.0, .83, .80)); d = smin(d, ell(m, (.42, -.28, .20), (.52, .42, .50)), .28)
        d = smin(d, smax(ear(m), -hollow(m), .05), .13); return smin(d, smin(ell(m, (.135, -.375, .79), (.185, .145, .15)), ell(p, (0, -.50, .72), (.15, .10, .13)), .05), .07)
    def stripes(p):
        x, y = np.abs(p[0]), p[1]; d = np.minimum(line2(x, y, [(0, .95), (0, .47)]) - .062, line2(x, y, [(.22, .92), (.185, .56)]) - .05)
        d = np.minimum(d, np.minimum(line2(x, y, [(1.1, .10), (.80, .05)]), line2(x, y, [(1.1, -.14), (.84, -.13)])) - .045); return 1 - step(-.012, .012, d)
    white = lambda p: 1 - step(-.05, .05, np.minimum(ell(mir(p), (.17, -.42, .8), (.36, .26, .5)), ell(p, (0, -.62, .6), (.5, .28, .6))))
    skin = paint('#F6A04D', ('#DE7A2C', stripes), ('#FFF3E3', white), ('#F9B4A6', lambda p: 1 - step(-.01, .04, hollow(mir(p)))), ('#FF8E7A', lambda p: .55 * blob(.66, -.27, .20, .13)(p)))
    body = lambda p: smin(ell(p, (0, -1.50, -.05), (.74, .72, .56)), ell(mir(p), (.55, -1.52, .1), (.3, .5, .34)), .2)
    nose = at(head, 0, -.255); smile = curve((0, -.33), (.02, -.45), (.14, -.44)) + curve((.14, -.44), (.235, -.43), (.255, -.355))
    return dict(scale=.90, move=(0, -.06), yaw=15, tilt=-4, parts=[
        Part(head, skin), Part(body, paint('#F6A04D', ('#FFF3E3', lambda p: 1 - step(-.03, .03, ell(p, (0, -1.3, .5), (.36, .6, .5)))))),
        Part(lambda p: torus(rot(p, 'x', 14, (0, -.86, 0)), (0, -.86, .02), .56, .085, 1.0), '#17A99B', 'soft'),
        Part(lambda p: smax(sph(p, (0, -1.04, .66), .125), -smax(np.abs(p[1] + F(1.07)) - F(.012), -p[2] + F(.6), .005), .01), '#FFC83D', 'metal', near((0, -1.04, .66), .2), .008),
        Part(lambda p: on(p, nose, (.082, .056, .05), .0), '#E8736F', 'gloss', near(nose[0], .15), .006),
        mouth(head, 0, -.44, .46, smile), *eyes(head, .405, -.045, .118, .150),
        drawn(head, [(.60, -.335), (.83, -.30)], .0095, '#C9772F'), drawn(head, [(.60, -.42), (.82, -.435)], .0095, '#C9772F')])


def stitch(p, n, rows, deep):
    a = np.arctan2(p[0], p[2]) * F(n / 2); b = p[1] * F(rows); return F(deep) * (np.abs(np.sin(a + np.abs(np.sin(b)) * F(.55))) + F(.35) * np.abs(np.sin(b)))
def zorro():
    ear = lambda p: cone(p, (.50, .34, -.05), (.80, 1.02, -.10), .43, .10, 1.9)
    hollow = lambda p: cone(p, (.525, .38, .165), (.785, .93, .10), .285, .045, 1.6)
    def head(p):
        m = mir(p); d = ell(p, (0, 0, 0), (.97, .80, .78)); d = smin(d, cone(m, (.48, -.20, .16), (1.03, -.36, .0), .43, .08), .22)
        d = smin(d, smax(ear(m), -hollow(m), .05), .13); return smin(d, cone(p, (0, -.27, .52), (0, -.37, 1.02), .34, .15), .20)
    white = lambda p: 1 - step(-.022, .022, p[1] - (F(-.275) + F(.37) * np.abs(p[0]) ** F(1.25)))
    skin = paint('#F4812F', ('#FFF6EA', lambda p: white(p) * (p[1] < .25)), ('#FFD9C2', lambda p: 1 - step(-.01, .035, hollow(mir(p)))), ('#3A2A31', lambda p: step(.79, .86, p[1]) * (hollow(mir(p)) > .012)),
                 ('#FF9A86', lambda p: .5 * blob(.66, -.20, .17, .11)(p)))
    scarf = lambda p: torus(rot(p, 'x', 8, (0, -.93, 0)), (0, -.93, .02), .54, .185, .92) + stitch(p, 34, 30, .011)
    tail = lambda p: smin(cone(p, (.30, -.98, .60), (.40, -1.55, .74), .13, .17, 1.9), sph(p, (.27, -.95, .60), .14), .08) + F(.010) * np.abs(np.sin((p[0] - F(.17) * p[1]) * F(38)))
    band = lambda p: step(.35, .45, np.abs(np.modf((p[1] + F(5)) * F(3.4))[0] - F(.5)) * 2)
    return dict(scale=.89, move=(0, .0), yaw=17, tilt=3, parts=[
        Part(head, skin, h=.012), Part(lambda p: ell(p, (0, -1.55, -.05), (.76, .70, .56)), paint('#F4812F', ('#FFF6EA', lambda p: 1 - step(-.03, .03, ell(p, (0, -1.4, .5), (.36, .6, .5)))))),
        Part(scarf, '#1FA997', 'wool'), Part(tail, paint('#1FA997', ('#FFF3DC', lambda p: 1 - band(p))), 'wool', ((0, .8), (-1.9, -.7), (.2, 1.1)), .01),
        Part(lambda p: ell(p, (0, -.305, 1.135), (.115, .085, .085)), '#2A2127', 'gloss', near((0, -.305, 1.135), .2), .008),
        mouth(head, 0, -.48, .36, [(0, -.41), (0, -.455)] + curve((0, -.455), (.05, -.545), (.17, -.50))), *eyes(head, .405, .015, .108, .140),
        drawn(head, curve((.31, .235), (.39, .285), (.48, .255)), .021, '#C25A1B')])

def panda():
    def head(p):
        m = mir(p); d = smin(ell(p, (0, 0, 0), (1.0, .86, .82)), ell(m, (.46, -.27, .20), (.54, .46, .50)), .28); return smin(d, ell(p, (0, -.34, .74), (.27, .20, .17)), .12)
    def patch(p):
        x, y = np.abs(p[0]) - F(.425), p[1] + F(.03); a = np.deg2rad(F(30)); u, v = x * np.cos(a) - y * np.sin(a), x * np.sin(a) + y * np.cos(a)
        return (1 - step(.95, 1.05, ln(u / F(.205), v / F(.285)))) * (p[2] > 0)
    leaf = lambda p, c, turn, tip: ell(rot(p, 'z', turn, c), (c[0] + .14, c[1], c[2]), (.17, .062, .022))
    c = (.80, -.60, .90)
    bamboo = lambda p: np.minimum(cone(p, (.10, -.455, .955), c, .032, .026), np.minimum(np.minimum(leaf(p, c, 38, 0), leaf(p, c, -8, 0)), leaf(p, (.62, -.56, .915), 82, 0)))
    nose = at(head, 0, -.245)
    ring = [Part(lambda p, a=at(head, s * .405, -.035), s=s: on(p, a, (.122, .153, .050), .0), '#5B566E', 'soft', near(at(head, s * .405, -.035)[0], .28), .008) for s in (-1, 1)]
    return dict(scale=.93, move=(0, .0), yaw=14, tilt=-5, parts=[
        Part(head, paint('#FBFAF8', ('#3A3745', patch), ('#FFA79E', lambda p: .55 * blob(.70, -.36, .16, .10)(p))), h=.011),
        Part(lambda p: smin(ell(mir(p), (.70, .64, -.14), (.31, .31, .22)), ell(mir(p), (.60, .50, -.12), (.2, .2, .15)), .1), paint('#2D2B36', ('#4A4757', lambda p: 1 - step(-.02, .04, ell(mir(p), (.72, .64, .08), (.17, .17, .12)))))),
        Part(lambda p: smin(ell(p, (0, -1.52, -.05), (.80, .74, .60)), ell(mir(p), (.62, -1.42, .1), (.34, .52, .36)), .15), '#2D2B36'),
        Part(lambda p: on(p, nose, (.108, .070, .065)), '#2A242C', 'gloss', near(nose[0], .2), .007),
        mouth(head, 0, -.40, .36, [(0, -.31), (0, -.375)] + curve((0, -.375), (.04, -.465), (.16, -.425))), *ring, *eyes(head, .405, -.035, .108, .138, lid='#F4EFFB'),
        Part(bamboo, paint('#5DB94B', ('#3C9A3F', lambda p: .5 * step(.0, .02, np.abs(np.modf((p[0] + F(3)) * F(6))[0] - F(.5)) - F(.42)))), 'soft', ((0, 1.2), (-.9, 0), (.6, 1.2)), .008)])

def rana():
    def lid(p): return sph(mir(p), (.50, .44, .10), .375)
    def head(p):
        m = mir(p); d = smin(ell(p, (0, -.17, 0), (1.03, .68, .76)), ell(m, (.54, -.32, .16), (.50, .41, .52)), .25); d = smin(d, lid(p), .14)
        return smax(d, -sph(m, (.525, .50, .30), .292), .03)
    smile = lambda x: F(-.17) - F(.27) * (1 - np.clip(np.abs(x) / F(.64), 0, 1) ** F(2.0))
    skin = paint('#7CCB4E', ('#F1F7C4', lambda p: (1 - step(-.05, .03, p[1] - smile(p[0]))) * (1 - step(.62, .86, np.abs(p[0]))) * (p[2] > 0)), ('#FF9D8C', lambda p: .75 * blob(.78, -.20, .15, .10)(p)),
                 ('#4E9E35', lambda p: 1 - step(.8, 1.1, np.minimum(ln((p[0] + F(.16)) / F(.07), (p[1] - F(.60)) / F(.05)), ln((p[0] - F(.05)) / F(.05), (p[1] - F(.42)) / F(.04))) + (p[2] < 0) * F(9))))
    ball = lambda p, s: sph(p, (s * .525, .50, .30), .275); parts = []
    for s in (-1, 1):
        parts.append(Part(lambda p, s=s: ball(p, s), '#FFFFFF', 'gloss', near((s * .525, .50, .30), .32), .01))
        parts.append(Face('eye', at(lambda p, s=s: ball(p, s), s * .505, .485), 0, rx=.135, ry=.155, ball=1))
    bow = lambda p: np.minimum(sph(p, (0, -.93, .66), .088), smin(cone(mir(p), (.07, -.93, .62), (.29, -.93, .58), .05, .165, 1.7), F(9.0) + p[0] * 0, .01) + F(.010) * np.abs(np.sin(p[1] * F(34))))
    return dict(scale=.92, move=(0, .02), yaw=12, tilt=4, parts=[
        Part(head, skin, h=.012), Part(lambda p: smin(ell(p, (0, -1.50, -.05), (.76, .70, .56)), ell(mir(p), (.55, -1.45, .1), (.32, .5, .34)), .2), paint('#7CCB4E', ('#F1F7C4', lambda p: 1 - step(-.03, .03, ell(p, (0, -1.35, .5), (.40, .6, .5)))))),
        mouth(head, 0, -.42, .66, [(x, float(smile(np.float32(x)))) for x in np.linspace(0, .62, 18)] + [(.665, -.135)], ink='#1F4A22'), *parts,
        drawn(head, [(.075, -.015), (.078, -.018)], .018, '#4E9E35'),
        Part(bow, '#E5484D', 'soft', ((-.6, .6), (-1.2, -.6), (.2, 1)), .009)])

def conejo():
    left = lambda p: cone(p, (-.29, .48, -.08), (-.44, 1.20, -.12), .20, .195, 1.9)
    inl = lambda p: cone(p, (-.305, .58, .06), (-.435, 1.17, .02), .115, .11, 1.5)
    right = lambda p: smin(cone(p, (.29, .48, -.08), (.44, 1.00, -.12), .20, .20, 1.9), cone(p, (.44, 1.00, -.10), (.90, .74, .02), .19, .165, 1.5), .10)
    inr = lambda p: cone(p, (.30, .56, .06), (.40, .86, .03), .105, .10, 1.5)
    def head(p):
        m = mir(p); d = smin(ell(p, (0, -.08, 0), (.86, .76, .75)), ell(m, (.40, -.34, .20), (.48, .39, .48)), .25)
        ears = np.minimum(smax(left(p), -inl(p), .04), smax(right(p), -inr(p), .04)); d = smin(d, ears, .10)
        return smin(d, ell(m, (.115, -.385, .73), (.165, .125, .14)), .06)
    spot = lambda p: 1 - step(.93, 1.05, ln((p[0] - F(.40)) / F(.30), (p[1] - F(.12)) / F(.36)) + (p[2] < 0) * F(9))
    skin = paint('#FCF5EC', ('#C99468', spot), ('#C99468', lambda p: (p[0] > 0) * step(.62, .70, p[1])), ('#F8B4B2', lambda p: 1 - step(-.005, .03, np.minimum(inl(p), inr(p)))), ('#FFA5A0', lambda p: .55 * blob(.58, -.32, .16, .10)(p)))
    nose = at(head, 0, -.275); neck = lambda p: torus(p, (0, -.86, .02), .47, .165, .95) + stitch(p, 30, 28, .012)
    return dict(scale=.86, move=(0, -.10), yaw=-14, tilt=-3, parts=[
        Part(head, skin, h=.012), Part(neck, '#FFC23C', 'wool'), Part(lambda p: smin(ell(p, (0, -1.56, -.05), (.74, .72, .56)), ell(mir(p), (.55, -1.52, .1), (.32, .5, .34)), .2) + F(.006) * np.abs(np.sin(p[0] * F(30))), '#FFC23C', 'wool'),
        Part(lambda p: on(p, nose, (.075, .050, .045)), '#F0808A', 'gloss', near(nose[0], .15), .006), Part(lambda p: smax(rbox(p, (0, -.52, .815), (.078, .068, .026), .022), -(np.abs(p[0]) - F(.006)), .006), '#FFFFFF', 'gloss', near((0, -.52, .815), .14), .005),
        mouth(head, 0, -.44, .40, [(0, -.33), (0, -.375)] + curve((0, -.375), (.035, -.47), (.15, -.455)) + curve((.15, -.455), (.21, -.44), (.225, -.39))), *eyes(head, .365, -.035, .105, .142)])

def ajolote():
    base = lambda p: smin(ell(p, (0, -.10, 0), (1.0, .69, .70)), ell(mir(p), (.54, -.24, .18), (.50, .42, .48)), .25)
    arms = [((.74, .30, -.12), (1.16, .74, -.16)), ((.88, .06, -.12), (1.40, .20, -.18)), ((.84, -.24, -.12), (1.30, -.42, -.16))]
    def gills(p):
        m = mir(p); d = None
        for a, b in arms:
            a, b = np.array(a), np.array(b); t = (b - a) / np.linalg.norm(b - a); side = np.array([-t[1], t[0], 0]); g = cone(m, a, b, .105, .062)
            for i, k in enumerate((.34, .54, .74, .93)):
                q = a + (b - a) * k
                for s in (-1, 1): g = smin(g, cone(m, q, q + side * s * (.165 - .02 * i) + t * .075, .044, .032), .035)
            d = g if d is None else np.minimum(d, g)
        return d
    skin = paint('#FFC4D3', ('#FFE6EC', lambda p: (1 - step(-.5, -.18, p[1]))), ('#FF7E9C', lambda p: .65 * blob(.70, -.20, .16, .10)(p)))
    hand = lambda p: smin(cone(mir(p), (.48, -1.30, .45), (.46, -.98, .72), .13, .115), np.minimum(np.minimum(cone(mir(p), (.46, -.98, .74), (.36, -.86, .80), .055, .05), cone(mir(p), (.46, -.98, .74), (.46, -.83, .80), .055, .05)), cone(mir(p), (.46, -.98, .74), (.56, -.86, .79), .055, .05)), .05)
    return dict(scale=.775, move=(0, .02), yaw=9, tilt=-4, parts=[
        Part(base, skin, h=.012), Part(gills, paint('#FF7FA6', ('#E23F7E', lambda p: step(.95, 1.4, ln(p[0], p[1])))), 'soft', h=.011),
        Part(lambda p: ell(p, (0, -1.25, -.05), (.60, .75, .46)), paint('#FFC4D3', ('#FFE6EC', lambda p: 1 - step(-.05, .05, ell(p, (0, -1.2, .45), (.36, .7, .4)))))), Part(hand, '#FFB3C7', h=.011),
        mouth(base, 0, -.27, .40, open=True), *eyes(base, .52, -.015, .092, .110),
        drawn(base, [(.115, .30), (.118, .30)], .026, '#FF9DB6'), drawn(base, [(.24, .38), (.243, .38)], .018, '#FF9DB6')])

def robot():
    glass = lambda p: rbox(p, (0, .0, .43), (.69, .49, .25), .24)
    shell = lambda p: smax(rbox(p, (0, 0, 0), (.88, .71, .62), .36), -(glass(p) - F(.018)), .025)
    lines = lambda p: smax(shell(p), -(np.abs(rbox(p, (0, 0, -.2), (.95, .52, .9), .2)) - F(.007)), .01)
    face = lambda p: smax(p[2] - F(.690), -(p[2] - F(.668)), .004); cyan = '#58F0FF'
    disc = lambda p, r, half, x: cyl(mir(p), (x, 0, 0), r, half, 'x', .035)
    return dict(scale=.90, move=(0, -.03), yaw=16, tilt=0, parts=[
        Part(shell, '#F2F4FA', 'gloss'), Part(glass, '#10131F', 'glass'),
        *eyes(glass, .275, .045, .080, .145, glow=1, ink=cyan), mouth(glass, 0, -.215, .32, curve((0, -.243), (.10, -.243), (.15, -.175)), ink=cyan),
        Part(lambda p: smax(ln((np.abs(p[0]) - F(.45)) / F(.085), (p[1] + F(.155)) / F(.045)) * F(.045) - F(.045), face(p), .004), '#FF6FA0', 'light', ((-.7, .7), (-.4, .1), (.5, .8)), .007),
        Part(lambda p: disc(p, .285, .085, .90), '#FF7A3D', 'vinyl'), Part(lambda p: disc(p, .175, .06, 1.0), '#F2F4FA', 'gloss'), Part(lambda p: disc(p, .07, .05, 1.06), '#FF7A3D', 'gloss'),
        Part(lambda p: smin(cone(p, (0, .66, 0), (0, .98, 0), .038), cyl(p, (0, .71, 0), .13, .045, 'y'), .05), '#AEB6C8', 'metal'), Part(lambda p: sph(p, (0, 1.06, 0), .125), '#FF5A4F', 'gloss'),
        Part(lambda p: cyl(p, (0, -.84, 0), .30, .2, 'y') + F(.022) * np.abs(np.sin(p[1] * F(38))), '#3A4058', 'soft'),
        Part(lambda p: rbox(p, (0, -1.54, 0), (.78, .58, .50), .34), '#F2F4FA', 'gloss'),
        Part(lambda p: cyl(p, (0, -1.13, .47), .075, .05, 'z', .02), cyan, 'glow', near((0, -1.13, .47), .2), .008)])

def pinguino():
    head = lambda p: smin(ell(p, (0, -.08, 0), (.88, .84, .78)), ell(mir(p), (.34, -.34, .18), (.46, .42, .48)), .2)
    def mask(p):
        x, y = np.abs(p[0]), p[1]; d = smin(ln((x - F(.29)) / F(.33), (y - F(.03)) / F(.34)) - 1, ln(x / F(.60), (y + F(.42)) / F(.38)) - 1, .25); return (1 - step(-.05, .05, d)) * (p[2] > 0)
    brim = lambda p: F(.36) - F(1.9) * np.maximum(0, np.abs(p[0]) - F(.60)) ** F(1.15) - F(.9) * (p[2] < -.05) * 0
    knit = lambda p: F(.012) * np.abs(np.sin(np.arctan2(p[0], p[2]) * F(24))) * np.abs(np.sin(p[1] * F(30)) * F(.5) + F(.5))
    def cap(p):
        d = smin(ell(p, (0, -.04, -.02), (.965, .93, .875)), ell(p, (0, .72, -.02), (.42, .28, .40)), .3); d = smax(d, brim(p) - p[1], .05); d = smax(d, F(-.62) - p[1] , .05)
        return smax(d, -(ell(p, (0, -.08, 0), (.86, .82, .76))), .02) + knit(p)
    def weave(p):
        a = np.arctan2(p[0], p[2]) / F(np.pi) * F(9); z = np.abs(np.modf(np.abs(a))[0] - F(.5)) * 2; y = p[1]; return z, y
    def zig(lo, hi, amp): return lambda p: (lambda z, y: step(-.012, .012, y - F(lo) - z * F(amp)) * (1 - step(-.012, .012, y - F(hi) - z * F(amp))))(*weave(p))
    ring = lambda lo, hi: lambda p: step(-.01, .01, p[1] - F(lo)) * (1 - step(-.01, .01, p[1] - F(hi)))
    wool = paint('#D8343F', ('#FFF4E0', zig(.47, .515, .09)), ('#FFC23C', ring(.685, .73)), ('#1FA997', zig(.76, .81, .07)), ('#FFF4E0', lambda p: 1 - step(.0, .02, np.abs(p[1] - brim(p) - F(.02)) - F(.028))))
    ball = lambda p, c, r: sph(p, c, r) + F(.02) * np.sin(p[0] * F(46)) * np.sin(p[1] * F(46)) * np.sin(p[2] * F(46))
    beak = lambda p: smax(smin(ell(p, (0, -.165, .80), (.165, .075, .235)), ell(p, (0, -.225, .78), (.12, .055, .16)), .02), -(np.abs(p[1] + F(.205) + F(.10) * np.abs(p[0])) - F(.005)), .008)
    return dict(scale=.92, move=(0, -.04), yaw=-13, tilt=4, parts=[
        Part(head, paint('#2A3350', ('#FFFFFF', mask), ('#FFA59B', lambda p: .7 * blob(.50, -.24, .15, .10)(p))), h=.011),
        Part(lambda p: smin(ell(p, (0, -1.45, -.05), (.86, .82, .62)), ell(mir(p), (.80, -1.35, .05), (.17, .55, .34)), .08), paint('#2A3350', ('#FFFFFF', lambda p: 1 - step(-.03, .03, ell(p, (0, -1.42, .55), (.58, .72, .5)))))),
        Part(cap, wool, 'wool', h=.011), Part(lambda p: ball(p, (0, 1.05, -.02), .185), paint('#FFC23C', ('#FFF4E0', lambda p: step(.2, .5, np.sin(p[0] * F(30)) * np.sin(p[1] * F(30))))), 'wool'),
        Part(lambda p: cone(mir(p), (.86, -.52, .12), (.93, -.92, .26), .034), '#FFF4E0', 'wool', h=.01), Part(lambda p: ball(mir(p), (.945, -1.0, .29), .105), '#FFC23C', 'wool', h=.011),
        Part(beak, paint('#FFA22E', ('#F07F1B', lambda p: 1 - step(-.215, -.195, p[1]))), 'gloss', ((-.3, .3), (-.4, 0), (.5, 1.2)), .008), *eyes(head, .325, .015, .092, .124)])

def torso(color, belly=None, y=-1.50, r=(.74, .72, .56), arm=(.55, -1.50, .1)):
    f = lambda p: smin(ell(p, (0, y, -.05), r), ell(mir(p), arm, (.30, .50, .34)), .2)
    return Part(f, paint(color, *([(belly, lambda p: 1 - step(-.03, .03, ell(p, (0, y + .18, .5), (.38, .6, .5))))] if belly else [])))
def between(lo, hi, f): return lambda p: (f(p) > F(lo)).astype(F) * (f(p) < F(hi))
def spots(*at_):
    """Lunares redondos, de frente: (x, y, radio)."""
    return lambda p: np.max([(ln(p[0] - F(x), p[1] - F(y)) < F(r)) * (p[2] > -.2) for x, y, r in at_], 0).astype(F)
def scarf(color, stripe=None, y=-.92, R=.54, r=.18):
    """Bufanda con una punta colgando."""
    ring = lambda p: torus(rot(p, 'x', 8, (0, y, 0)), (0, y, .02), R, r, .92)
    tail = lambda p: smin(cone(p, (.30, y - .05, .60), (.40, y - .62, .74), .13, .17, 1.9), sph(p, (.27, y - .02, .60), .14), .08)
    band = lambda p: (np.abs(np.modf((p[1] + F(5)) * F(3.4))[0] - F(.5)) < .25).astype(F)
    around = lambda p: (np.abs(np.modf(np.arctan2(p[0], p[2]) * F(1.9) + F(9.25))[0] - F(.5)) < .22).astype(F)
    return [Part(ring, paint(color, *([(stripe, around)] if stripe else [])), 'soft'), Part(tail, paint(color, *([(stripe, band)] if stripe else [])), 'soft', ((0, .8), (-1.9, -.7), (.2, 1.1)), .01)]
def nose(head, y, rx, ry, color='#2A2127', deep=.07): 
    n = at(head, 0, y); return Part(lambda p: on(p, n, (rx, ry, deep)), color, 'gloss', near(n[0], rx + .1), .007)
def snout(y0, y1): return [(0, y0), (0, y1)] + curve((0, y1), (.04, y1 - .10), (.17, y1 - .055))

def perro():
    def head(p): 
        m = mir(p); d = smin(ell(p, (0, .0, 0), (.90, .84, .80)), ell(m, (.36, -.30, .22), (.46, .40, .48)), .25); return smin(d, ell(p, (0, -.33, .70), (.33, .25, .26)), .12)
    ear = lambda p: smin(cone(mir(p), (.62, .56, -.02), (1.02, .10, .06), .19, .25, 1.7), cone(mir(p), (1.02, .10, .06), (1.0, -.26, .12), .25, .22, 1.7), .1)
    patch = lambda p: (ln((p[0] - F(.40)) / F(.31), (p[1] - F(.10)) / F(.40)) < 1) * (p[2] > 0) + (p[0] > .1) * (p[1] > F(.42)) * (p[2] > -2) * (ln((p[0] - F(.62)) / F(.5), (p[1] - F(.62)) / F(.36)) < 1)
    tag = (0, -1.02, .68)
    return dict(scale=.90, move=(0, .0), yaw=13, tilt=-5, parts=[
        Part(head, paint('#FFF8EF', ('#B9784A', lambda p: np.clip(patch(p).astype(F), 0, 1)), ('#FFA79E', lambda p: .55 * blob(.60, -.34, .16, .10)(p))), h=.012), Part(ear, '#9A5F38'),
        torso('#FFF8EF', y=-1.44), Part(lambda p: torus(rot(p, 'x', 10, (0, -.84, 0)), (0, -.84, .02), .53, .105), '#E5484D', 'soft'), Part(lambda p: sph(p, tag, .125), '#FFC83D', 'metal', near(tag, .2), .008),
        nose(head, -.20, .125, .088), mouth(head, 0, -.42, .38, snout(-.28, -.36)), *eyes(head, .37, .055, .108, .138)])

def bear(fur, ear_in, muzzle, dress, ear=(.70, .60), er=.27, look=dict(), noses=(.115, .078)):
    def head(p):
        m = mir(p); d = smin(ell(p, (0, 0, 0), (.98, .85, .82)), ell(m, (.44, -.28, .20), (.52, .45, .50)), .28); return smin(d, ell(p, (0, -.35, .72), (.33, .245, .22)), .08)
    x, y = ear; ears = lambda p: smin(ell(mir(p), (x, y, -.12), (er, er, .20)), ell(mir(p), (x - .1, y - .14, -.12), (.2, .2, .15)), .1)
    return dict(dict(scale=.92, move=(0, -.01), yaw=14, tilt=4, parts=[
        Part(head, paint(fur, (muzzle, lambda p: (ln(p[0] / F(.36), (p[1] + F(.36)) / F(.255)) < 1) * (p[2] > 0)), ('#FF9A86', lambda p: .55 * blob(.68, -.28, .16, .10)(p))), h=.012),
        Part(ears, paint(fur, (ear_in, lambda p: (ell(mir(p), (x + .01, y + .0, .10), (er * .58, er * .58, .14)) < 0).astype(F)))), *dress,
        nose(head, -.24, *noses), mouth(head, 0, -.44, .36, snout(-.31, -.385)), *eyes(head, .395, .01, .104, .136)]), **look)
def oso():
    shirt = torso('#E5484D'); shirt.color = paint('#E5484D', ('#FFF4E0', lambda p: (np.abs(np.modf((p[1] + F(5)) * F(3.6))[0] - F(.5)) < .22).astype(F)))
    collar = Part(lambda p: torus(p, (0, -.90, .02), .47, .09), '#E5484D', 'soft'); return bear('#B0713F', '#E3A877', '#F6DDB9', [shirt, collar])
def polar(): return bear('#F4F8FD', '#BFD3EA', '#FFFFFF', [torso('#F4F8FD'), *scarf('#2E7BE4', '#FFFFFF')], (.66, .62), .225, dict(yaw=-14, tilt=-4), (.13, .09))

def ballena():
    def head(p):
        m = mir(p); d = ell(p, (0, -.42, 0), (1.13, .92, .95)); return smin(d, ell(m, (.45, -.62, .15), (.72, .62, .75)), .3)
    line = lambda x: F(-.50) - F(.30) * (1 - np.clip(np.abs(x) / F(.95), 0, 1) ** F(2.0)); belly = lambda p: (p[1] < line(p[0]) - F(.02)) * (p[2] > 0)
    fold = lambda p: belly(p) * (np.abs(np.modf(np.abs(p[0]) * F(4.2) + F(.5))[0] - F(.5)) < .055)
    fin = lambda p: cone(mir(p), (1.0, -.78, .10), (1.36, -.52, .22), .20, .13, 2.2)
    jet = lambda p: np.minimum(smin(cone(p, (0, .42, 0), (0, .74, 0), .075, .085), smin(cone(mir(p), (0, .74, 0), (.24, .90, 0), .085, .10), cone(mir(p), (.24, .90, 0), (.42, .74, 0), .10, .085), .05), .05), F(9))
    drop = lambda p: np.minimum(sph(p, (.0, 1.10, 0), .085), sph(mir(p), (.47, .53, .02), .065))
    return dict(scale=.80, move=(0, .06), yaw=13, tilt=3, parts=[
        Part(head, paint('#4C9BE8', ('#EAF6FF', lambda p: belly(p).astype(F)), ('#B9DAF3', lambda p: fold(p).astype(F)), ('#FF9DB0', lambda p: .7 * blob(.72, -.36, .14, .09)(p)), ('#3B84CF', spots((-.30, .28, .05), (-.12, .36, .035), (.28, .33, .045)))), h=.012),
        Part(fin, '#3B84CF'), Part(jet, '#BDE9FF', 'gloss'), Part(drop, '#BDE9FF', 'gloss'),
        mouth(head, 0, -.62, .5, [(x, float(line(np.float32(x))) + .02) for x in np.linspace(0, .50, 14)], ink='#1C4478'), *eyes(head, .50, -.16, .105, .135)])

def medusa():
    def bell(p):
        d = ell(p, (0, .06, 0), (.92, .92, .86)); a = np.arctan2(p[0], p[2]); d = smax(d, F(-.26) + F(.07) * np.cos(a * F(9)) - p[1], .10); return d
    def arms(p):
        d = None
        for x, z, f, l in ((-.55, .10, 0, .95), (-.20, .34, 1.6, 1.10), (.20, .34, 3.0, 1.02), (.55, .10, 4.4, .95)):
            w = F(.10) * np.sin(p[1] * F(6.5) + F(f)); q = (p[0] - w, p[1], p[2]); c = cone(q, (x, -.20, z), (x, -.25 - l, z), .115, .05); d = c if d is None else np.minimum(d, c)
        return d * F(.8)
    return dict(scale=.93, move=(0, .06), yaw=-12, tilt=-5, parts=[
        Part(bell, paint('#C9A2F5', ('#E6D2FF', spots((-.42, .56, .10), (-.18, .72, .065), (.40, .62, .085), (.58, .40, .05))), ('#A97BE6', lambda p: (p[1] < F(-.17) + F(.07) * np.cos(np.arctan2(p[0], p[2]) * F(9))).astype(F)), ('#FF8FB8', lambda p: .75 * blob(.58, -.03, .14, .09)(p))), h=.012),
        Part(arms, '#F0A8D8', 'soft', h=.012), mouth(bell, 0, -.03, .30, curve((0, -.045), (.08, -.045), (.13, .02))), *eyes(bell, .34, .15, .098, .126)])

def fantasma():
    def head(p):
        a = np.arctan2(p[0], p[2]); low = np.clip((F(-.10) - p[1]) / F(1), 0, 1); r = ln(p[0], p[2] * F(1.12)); up = np.maximum(p[1] - F(.18), 0)
        d = ln(r, up * F(.95)) - F(.78) - low * (F(.10) + F(.07) * np.cos(a * F(7))); d = smax(d, F(-1.02) + F(.10) * np.cos(a * F(7)) - p[1], .10)
        return smin(d, cone(mir(p), (.66, -.30, .18), (1.02, -.02, .34), .19, .135), .12)
    hat = lambda p: smin(cone(rot(p, 'z', -14, (0, .9, 0)), (0, .92, .0), (.02, 1.30, .0), .27, .06), F(9) + p[0] * 0, .01); q = lambda p: rot(p, 'z', -14, (0, .9, 0))
    brim = lambda p: ell(q(p), (0, .86, .02), (.52, .055, .46))
    return dict(scale=.88, move=(0, -.06), yaw=12, tilt=5, parts=[
        Part(head, paint('#F7F5FF', ('#FF9DB6', lambda p: .75 * blob(.50, -.02, .14, .09)(p))), h=.012),
        Part(hat, paint('#5A3FA8', ('#FFC23C', lambda p: (np.abs(q(p)[1] - F(.95)) < .055).astype(F)))), Part(brim, '#5A3FA8'),
        mouth(head, 0, -.10, .32, open=True), *eyes(head, .30, .20, .100, .150)])

def hongo():
    stem = lambda p: smin(ell(p, (0, -.62, 0), (.64, .66, .60)), ell(p, (0, -.95, 0), (.72, .52, .64)), .2)
    def cap(p): d = ell(p, (0, .20, 0), (1.18, .94, 1.0)); return smax(smax(d, F(-.07) - p[1] + F(.05) * p[2], .14), -ell(p, (0, -.30, 0), (.95, .32, .80)), .05)
    dots = [at(cap, x, y) + (r,) for x, y, r in ((-.55, .40, .20), (.12, .62, .235), (.72, .28, .17), (-.05, .14, .115), (-.93, .12, .10), (.40, .98, .12), (-.32, .93, .11))]
    spot = lambda p: np.max([ln(p[0] - F(c[0]), p[1] - F(c[1]), p[2] - F(c[2])) < F(r) for c, n, r in dots], 0).astype(F)
    return dict(scale=.92, move=(0, .06), yaw=12, tilt=-5, parts=[
        Part(stem, paint('#FFF1DC', ('#FF9A86', lambda p: .65 * blob(.42, -.58, .12, .08)(p))), h=.012), Part(cap, paint('#E8443F', ('#FFF7EA', spot), ('#F6D9B8', lambda p: (p[1] < F(-.055) + F(.05) * p[2]).astype(F))), h=.012),
        mouth(stem, 0, -.60, .30, curve((0, -.625), (.08, -.625), (.125, -.565))), *eyes(stem, .27, -.40, .092, .122)])

def cactus():
    def body(p): a = np.arctan2(p[0], p[2]); d = cone(p, (0, .28, 0), (0, -.80, 0), .62, .60); return d + F(.028) * np.abs(np.cos(a * F(5))) ** F(.5) * 0 + F(0)
    arm = lambda p: np.minimum(smin(cone(p, (-.55, -.34, 0), (-.92, -.30, .02), .165), cone(p, (-.94, -.28, .02), (-.96, .16, .02), .175, .165), .06), smin(cone(p, (.55, -.12, 0), (.90, -.06, .02), .150), cone(p, (.92, -.04, .02), (.94, .40, .02), .160, .150), .06))
    pot = lambda p: np.minimum(smax(ln(p[0], p[2]) - F(.80) - F(.22) * (p[1] + F(.95)), np.abs(p[1] + F(1.45)) - F(.6), .06) * F(.95), cyl(p, (0, -.94, 0), .90, .15, 'y', .08))
    ribs_ = lambda p: (np.abs(np.modf(np.arctan2(p[0], p[2]) * F(2.55) + F(20.5))[0] - F(.5)) < .035) * (np.abs(np.arctan2(p[0], p[2])) > .75) * (p[1] < .60)
    petal = lambda p: np.min([ell(p, (.14 + .155 * np.cos(t), .93 + .125 * np.sin(t), .16 + .04 * np.sin(t)), (.125, .105, .09)) for t in np.linspace(0, 2 * np.pi, 6)[:5] + .3], 0)
    thorn = [at(body, x, y) for x, y in ((-.36, .60), (.40, .52), (-.50, .30), (.47, -.52), (-.42, -.56))]
    return dict(scale=.93, move=(0, .03), yaw=-10, tilt=3, parts=[
        Part(body, paint('#5DB85A', ('#3F9548', lambda p: np.clip(ribs_(p).astype(F), 0, 1)), ('#FF9A86', lambda p: .7 * blob(.42, -.24, .11, .075)(p))), h=.012), Part(arm, '#5DB85A'), Part(pot, paint('#DB7443', ('#F09A66', lambda p: (p[1] > -1.10).astype(F)))),
        Part(petal, '#FF7FB0', 'soft'), Part(lambda p: sph(p, (.14, .93, .27), .085), '#FFD24A', 'soft', near((.14, .93, .27), .14), .008),
        *[Part(lambda p, a=a: on(p, a, (.026, .058, .03)), '#EAF7D8', 'light', near(a[0], .09), .006) for a in thorn],
        mouth(body, 0, -.27, .30, curve((0, -.30), (.08, -.30), (.125, -.235))), *eyes(body, .27, -.04, .092, .122)])

def nube():
    def body(p):
        d = None
        for x, y, z, r in ((0, -.02, .05, .66), (-.55, -.26, .02, .50), (.58, -.22, 0, .52), (-.28, .24, -.08, .48), (.34, .30, -.10, .50), (-.92, -.46, -.02, .34), (.98, -.42, -.04, .36), (0, -.42, .12, .58)):
            q = sph(p, (x, y, z), r); d = q if d is None else smin(d, q, .06)
        return smax(d, F(-.80) - p[1], .16)
    arc = lambda p: ln(p[0] - F(.42), p[1] + F(.30)); bow = lambda p: smax(smax(np.abs(arc(p) - F(1.02)) - F(.215), np.abs(p[2] + F(.42)) - F(.10), .05), F(-.4) - p[1], .02)
    ring = lambda lo, hi: lambda p: ((arc(p) > F(lo)) * (arc(p) < F(hi))).astype(F)
    rain = lambda p: np.min([cone(p, (x, y, .15), (x + .07, y + .23, .15), .125, .03) for x, y in ((-.56, -1.12), (.02, -1.20), (.60, -1.10))], 0)
    return dict(scale=.85, move=(-.03, .06), yaw=10, tilt=-3, parts=[
        Part(body, paint('#FFFFFF', ('#FF9DB6', lambda p: .75 * blob(.54, -.30, .14, .09)(p))), h=.012), Part(bow, paint('#FFC93C', ('#FF5F6D', ring(1.15, 2)), ('#FF9F45', ring(1.05, 1.15)), ('#4FC77B', ring(.88, .965)), ('#4C9BE8', ring(0, .88))), 'soft', h=.012),
        Part(rain, '#8FD3FF', 'gloss'), mouth(body, 0, -.33, .34, curve((0, -.35), (.09, -.35), (.145, -.28))), *eyes(body, .32, -.12, .104, .136)])

def caracol():
    head = lambda p: smin(ell(p, (-.22, -.28, .38), (.68, .60, .56)), smin(ell(p, (-.20, -1.05, .30), (.60, .72, .50)), ell(p, (.30, -1.42, .2), (1.02, .40, .55)), .2), .16)
    c = (.42, .10, -.38); shell = lambda p: ell(p, c, (.92, .90, .46))
    def coil(p):
        x, y = p[0] - F(c[0]), p[1] - F(c[1]); r, a = ln(x, y), np.arctan2(y, x) / F(2 * np.pi); return (np.abs(np.modf(r / F(.30) - a + F(8))[0] - F(.5)) > .37).astype(F) * (r < .86)
    rod = lambda p: np.minimum(cone(p, (-.44, .20, .40), (-.62, .72, .36), .062, .055), cone(p, (-.04, .22, .38), (.06, .76, .34), .062, .055)); tip = lambda p: np.minimum(sph(p, (-.64, .80, .36), .135), sph(p, (.07, .84, .34), .135))
    shade = lambda p: tr(p, (-.22, 0, 0)); f = lambda q: head((q[0] - F(.22), q[1], q[2]))
    es = [Face('eye', at(head, -.22 + s * .29, -.20), 0, rx=.098, ry=.128) for s in (-1, 1)]; pts = curve((-.13, -.36), (0, -.50), (.13, -.36))
    return dict(scale=.84, move=(-.10, .07), yaw=8, tilt=0, parts=[
        Part(head, paint('#F9DDB1', ('#FF9A86', lambda p: .7 * blob(.49, -.38, .13, .085)(shade((p[0] + F(.0), p[1], p[2]))))), h=.012), Part(shell, paint('#E58A4A', ('#A9552A', coil)), h=.012), Part(rod, '#F9DDB1'), Part(tip, '#FFB55E'),
        Face('mouth', at(head, -.22, -.41), 0, w=.34, pts=[at(head, x - .22, y)[0] for x, y in pts]), *es])

def tetera():
    body = lambda p: smax(ell(p, (0, -.32, 0), (.94, .82, .86)), F(-1.06) - p[1], .10); foot = lambda p: cyl(p, (0, -1.06, 0), .56, .09, 'y', .05)
    spout = lambda p: smin(cone(p, (-.72, -.44, 0), (-1.10, -.14, .02), .22, .135), cone(p, (-1.10, -.14, .02), (-1.24, .22, .03), .135, .11), .08)
    def grip(p): x, y, z = tr(p, (.96, -.26, 0)); return ln(ln(x / F(.86), y) - F(.40), z) - F(.095)
    lid = lambda p: np.minimum(smax(ell(p, (0, .30, 0), (.60, .32, .56)), F(.30) - p[1], .05), cyl(p, (0, .32, 0), .62, .055, 'y', .04)); knob = lambda p: sph(p, (0, .72, 0), .135)
    band = lambda p: (p[1] < F(-.80) + F(.045) * np.cos(np.arctan2(p[0], p[2]) * F(12))).astype(F)
    steam = lambda p: cone((p[0] - F(.07) * np.sin(p[1] * F(11)), p[1], p[2]), (-1.20, .58, .03), (-1.14, 1.02, .03), .075, .125)
    return dict(scale=.76, move=(.03, .07), yaw=6, tilt=-4, parts=[
        Part(body, paint('#35B9A8', ('#FFF4E0', band), ('#FF9A86', lambda p: .8 * blob(.52, -.40, .14, .09)(p))), h=.012), Part(foot, '#23988A'), Part(spout, '#35B9A8'), Part(grip, '#FFC23C'), Part(lid, '#FFF4E0'), Part(knob, '#FFC23C', 'gloss'),
        Part(steam, '#FFFFFF', 'soft'), mouth(body, 0, -.42, .34, curve((0, -.44), (.09, -.44), (.145, -.37))), *eyes(body, .32, -.20, .104, .136)])

def leon():
    n = 13; tuft = [(.0 + .82 * np.cos(t), -.04 + .80 * np.sin(t)) for t in np.linspace(0, 2 * np.pi, n + 1)[:-1] + np.pi / 2]
    def mane(p):
        d = ell(p, (0, -.04, -.16), (.98, .96, .42))
        for x, y in tuft: d = smin(d, ell(p, (x, y, -.16), (.30, .30, .26)), .04)
        return d
    def head(p):
        m = mir(p); d = smin(ell(p, (0, -.04, .16), (.78, .72, .70)), ell(m, (.33, -.28, .32), (.40, .34, .42)), .2); return smin(d, smin(ell(m, (.125, -.37, .86), (.17, .135, .14)), ell(p, (0, -.47, .80), (.14, .09, .12)), .05), .07)
    ears = lambda p: ell(mir(p), (.60, .58, .16), (.20, .20, .13))
    return dict(scale=.90, move=(0, .02), yaw=-13, tilt=4, parts=[
        Part(mane, '#C4622A'), Part(head, paint('#FFC65C', ('#FFF3DC', lambda p: 1 - step(-.05, .05, np.minimum(ell(mir(p), (.15, -.40, .9), (.29, .22, .5)), ell(p, (0, -.56, .7), (.36, .20, .6))))), ('#FF9A7A', lambda p: .6 * blob(.55, -.24, .14, .09)(p))), h=.012),
        Part(ears, paint('#FFC65C', ('#F08C5A', lambda p: (ell(mir(p), (.60, .58, .28), (.115, .115, .12)) < 0).astype(F)))), torso('#FFC65C', '#FFF3DC', -1.55), nose(head, -.24, .095, .066, '#6B3226', .05),
        mouth(head, 0, -.42, .40, [(0, -.30), (0, -.36)] + curve((0, -.36), (.04, -.46), (.18, -.41))), *eyes(head, .32, .0, .098, .130)])

def ninja():
    head = lambda p: smin(ell(p, (0, -.05, 0), (.92, .86, .82)), ell(mir(p), (.38, -.30, .18), (.50, .42, .48)), .2); face = lambda p: (ln(p[0] / F(.74), (p[1] + F(.03)) / F(.275)) ** F(1) < 1) * (p[2] > 0)
    slot = lambda p: (np.maximum(np.abs(p[0]) - F(.42), 0) ** 2 + (p[1] + F(.03)) ** 2 < F(.27) ** 2) * (p[2] > 0)
    carved = lambda p: head(p); y = lambda p: p[1] - F(.36) - F(.10) * p[2] * 0
    band = lambda p: smax(head(p) - F(.055), np.abs(y(p)) - F(.125), .03); plate = at(band, 0, .36)
    knot = lambda p: np.min([sph(p, (.93, .36, -.14), .135), cone(p, (.98, .36, -.16), (1.36, .66, -.24), .07, .135, 1.8), cone(p, (.98, .34, -.16), (1.42, .22, -.24), .07, .125, 1.8)], 0)
    sword = lambda p: cone(p, (-.62, -.80, -.46), (-1.02, .62, -.52), .085); wrap = lambda p: (np.abs(np.modf(p[1] * F(5.5) + F(9))[0] - F(.5)) < .2).astype(F)
    guard = lambda p: ell(rot(p, 'z', 16, (-.80, -.16, -.49)), (-.80, -.16, -.49), (.24, .055, .17))
    return dict(scale=.90, move=(-.02, .0), yaw=11, tilt=3, parts=[
        Part(carved, paint('#34344A', ('#FFD9B3', lambda p: slot(p).astype(F)), ('#FF9A86', lambda p: .6 * (blob(.56, -.13, .12, .075)(p)) * slot(p))), h=.012), Part(band, '#E5484D', 'soft'), Part(knot, '#E5484D', 'soft'),
        Part(lambda p: on(p, plate, (.27, .085, .035)), '#D5DCEA', 'metal', near(plate[0], .32), .008), torso('#34344A'), Part(lambda p: torus(p, (0, -.93, .02), .50, .13), '#E5484D', 'soft'),
        Part(sword, paint('#FFC23C', ('#5B3A2A', wrap)), 'soft'), Part(guard, '#FFC23C', 'metal'), mouth(head, 0, -.52, .3, none=1), *eyes(head, .33, -.04, .100, .128)])

def piedra():
    def body(p):
        d = smin(ell(p, (0, -.46, 0), (1.10, .86, .84)), ell(p, (.22, -.12, -.04), (.74, .74, .70)), .22)
        for n, k in (((-.62, .74, .22), .60), ((.80, .52, .20), .84), ((.10, .96, .24), .585), ((-.92, -.06, .34), .98), ((.94, -.20, .22), 1.04), ((-.34, .52, .78), .665), ((.45, .42, .78), .72)):
            n = np.array(n) / np.linalg.norm(n); d = smax(d, p[0] * F(n[0]) + p[1] * F(n[1]) + p[2] * F(n[2]) - F(k), .045)
        return smax(d, F(-1.12) - p[1], .10)
    stem = lambda p: cone(p, (.14, .50, .05), (.18, .86, .06), .045, .038); leaf = lambda p: np.minimum(ell(rot(p, 'z', 32, (.18, .86, .06)), (.42, .86, .06), (.27, .125, .06)), ell(rot(p, 'z', -38, (.18, .86, .06)), (-.05, .86, .06), (.24, .115, .06)))
    moss = lambda p: ((p[1] > F(.30) + F(.07) * np.sin(p[0] * F(13)) - F(.18) * np.abs(p[0] - F(.1))) * (p[2] > -9)).astype(F)
    return dict(scale=.90, move=(0, .03), yaw=11, tilt=0, parts=[
        Part(body, paint('#A9B0C4', ('#7CCB5C', moss), ('#8E96AD', spots((-.74, -.30, .055), (-.60, -.86, .07), (.80, -.62, .06), (.66, -.90, .04))), ('#FF9A9A', lambda p: .7 * blob(.58, -.54, .13, .085)(p))), h=.012),
        Part(stem, '#4FA63F'), Part(leaf, '#6CC850'), mouth(body, 0, -.57, .32, curve((0, -.60), (.085, -.60), (.135, -.53))), *eyes(body, .34, -.34, .100, .130)])

def elefante():
    head = lambda p: smin(ell(p, (0, .04, 0), (.80, .80, .76)), ell(mir(p), (.30, -.28, .18), (.46, .38, .46)), .22)
    ear = lambda p: ell(rot(mir(p), 'y', 22, (.62, .05, -.1)), (1.02, .02, -.12), (.52, .64, .12)); inside = lambda p: (ell(rot(mir(p), 'y', 22, (.62, .05, -.1)), (1.05, .0, .0), (.36, .47, .13)) < 0).astype(F)
    path = [(0, -.26, .66), (0, -.52, .93), (.02, -.80, 1.02), (.10, -1.02, 1.04), (.28, -1.12, 1.03), (.43, -1.01, 1.02)]; rad = (.215, .185, .160, .142, .128, .125)
    def trunk(p):
        d = None
        for a, b, r, q in zip(path, path[1:], rad, rad[1:]): c = cone(p, a, b, r, q); d = c if d is None else smin(d, c, .03)
        return d
    folds = lambda p: (np.abs(np.modf(p[1] * F(7) + F(.35) + F(9))[0] - F(.5)) < .07) * (np.abs(p[0]) < .13) * (p[1] < -.42) * (p[1] > -.92) * (p[2] > .8)
    tusk = lambda p: cone(mir(p), (.25, -.44, .62), (.33, -.64, .80), .065, .035)
    return dict(scale=.80, move=(0, .06), yaw=10, tilt=-4, parts=[
        Part(head, paint('#A9B4DA', ('#FF9AAE', lambda p: .65 * blob(.52, -.26, .13, .085)(p))), h=.012), Part(ear, paint('#A9B4DA', ('#F6B3C6', inside))), Part(trunk, paint('#A9B4DA', ('#8792BD', lambda p: folds(p).astype(F))), h=.012),
        Part(tusk, '#FFF8EA', 'gloss'), torso('#A9B4DA', '#C6CEEA', -1.50), mouth(head, 0, -.5, .3, none=1), *eyes(head, .38, .02, .100, .130)])

def tostada():
    def flat(p, g):
        x, y = np.abs(p[0]), p[1]; top = ln((x - F(.40)) / F(1.0), (y - F(.46)) / F(.86)) - F(.50); mid = ln(np.maximum(x - F(.62), 0), np.maximum(np.abs(y + F(.36)) - F(.62), 0)) - F(.16); return smin(smin(top, mid, .10), np.maximum(x - F(.3), np.abs(y - F(.4)) - F(.40)), .1) + F(g)
    slab = lambda p: smax(flat(p, 0), np.abs(p[2]) - F(.24), .12); crumb = lambda p: (flat(p, .125) < 0) * (p[2] > 0)
    face = lambda p: slab(p); b = lambda p: rot(p, 'z', -12, (.10, .56, .30)); butter = lambda p: smin(rbox(b(p), (.10, .58, .30), (.27, .17, .085), .06), ell(p, (.26, .34, .24), (.12, .20, .07)), .07)
    arm = lambda p: cone(mir(p), (.74, -.46, .06), (1.10, -.20, .22), .085, .095)
    return dict(scale=.93, move=(0, .06), yaw=17, tilt=-4, parts=[
        Part(slab, paint('#C27A3A', ('#FFE3AE', lambda p: crumb(p).astype(F)), ('#F0C27C', lambda p: crumb(p) * spots((-.56, .52, .05), (-.40, .72, .032), (.58, -.66, .05), (-.55, -.72, .04), (.40, -.80, .03))(p)), ('#FF9A7A', lambda p: .7 * blob(.50, -.28, .14, .09)(p) * crumb(p))), h=.012),
        Part(butter, '#FFD84D', 'gloss'), Part(arm, '#C27A3A'), mouth(face, 0, -.30, .36, curve((0, -.33), (.095, -.33), (.155, -.255))), *eyes(face, .31, -.07, .104, .138)])

ALL = dict(gato=gato, perro=perro, zorro=zorro, oso=oso, polar=polar, panda=panda, conejo=conejo, rana=rana, ballena=ballena, medusa=medusa, fantasma=fantasma, hongo=hongo, cactus=cactus, nube=nube, caracol=caracol, tetera=tetera,
           ajolote=ajolote, pinguino=pinguino, leon=leon, robot=robot, ninja=ninja, piedra=piedra, elefante=elefante, tostada=tostada)
def who(name):
    w = ALL[name](); return dict(w, face=[p for p in w['parts'] if isinstance(p, Face)], parts=[p for p in w['parts'] if isinstance(p, Part)])
