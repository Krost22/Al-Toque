"""Fotografía cada modelo por capas (color, inclinación, pieza, fondo y luz) y dice dónde cae la cara. python estudio.py salida lado personaje…"""
import sys, time, math, json, pathlib
import numpy as np, bpy
from mathutils import Vector
sys.path.insert(0, str(pathlib.Path(__file__).parent))
import personajes

MATS = ['vinyl', 'soft', 'gloss', 'eye', 'line', 'glass', 'metal', 'wool', 'glow', 'light']
AWAY = 2.5 * 90 / 36  # la cámara: a esta distancia caben 2,5 unidades
# El dibujo se sale de la ficha (que va de 0 a 100): así, al saltar o ladearse, no se ve cortado.
BOX = (-6, -6, 106, 120)

def pose(who):
    k = who.get('scale', 1.0); dx, dy = who.get('move', (0, 0)); return k, (dx, 0, dy), [math.radians(who.get(a, b)) for a, b in (('nod', 4), ('tilt', 0), ('yaw', 14))]

def build(who, side):
    bpy.ops.wm.read_factory_settings(use_empty=True); s = bpy.context.scene; s.render.engine = 'CYCLES'; s.cycles.device = 'CPU'; s.cycles.use_denoising = False; s.cycles.max_bounces = 0; s.cycles.pixel_filter_type = 'BOX'
    wide, high = (BOX[2] - BOX[0]) / 100, (BOX[3] - BOX[1]) / 100; s.render.resolution_x, s.render.resolution_y = round(side * wide), round(side * high); s.render.film_transparent = True; s.view_settings.view_transform = 'Raw'
    s.render.image_settings.file_format = 'PNG'; s.render.image_settings.color_mode = 'RGBA'; s.render.image_settings.color_depth = '16'
    root = bpy.data.objects.new('root', None); s.collection.objects.link(root); parts = []
    for i, part in enumerate(who['parts']):
        v, f, n, _ = part.mesh(); me = bpy.data.meshes.new(f'm{i}'); me.vertices.add(len(v)); me.vertices.foreach_set('co', np.stack([v[:, 0], -v[:, 2], v[:, 1]], 1).ravel())
        me.loops.add(len(f) * 3); me.loops.foreach_set('vertex_index', f.astype(np.int32).ravel()); me.polygons.add(len(f)); me.polygons.foreach_set('loop_start', np.arange(0, len(f) * 3, 3, dtype=np.int32))
        me.update(calc_edges=True); me.polygons.foreach_set('use_smooth', np.ones(len(f), bool)); me.normals_split_custom_set_from_vertices(np.stack([n[:, 0], -n[:, 2], n[:, 1]], 1).tolist())
        o = bpy.data.objects.new(f'p{i}', me); s.collection.objects.link(o); o.parent = root; me.materials.append(bpy.data.materials.new('x')); parts.append(o); o.visible_shadow = part.mat not in ('line', 'eye', 'light', 'glow')
    k, where, turn = pose(who); root.scale = (k,) * 3; root.location = where; root.rotation_euler = turn
    cam = bpy.data.cameras.new('c'); cam.lens = 90; cam.sensor_fit = 'HORIZONTAL'; cam.sensor_width = 36 * wide; cam.shift_x = ((BOX[0] + BOX[2]) / 2 - 50) / 100 / wide; cam.shift_y = -((BOX[1] + BOX[3]) / 2 - 50) / 100 / wide; o = bpy.data.objects.new('c', cam); s.collection.objects.link(o)
    o.location = (0, -AWAY * .995, AWAY * .06); o.rotation_euler = (-o.location).to_track_quat('-Z', 'Y').to_euler(); s.camera = o; w = bpy.data.worlds.new('w'); s.world = w; w.use_nodes = True
    w.node_tree.nodes['Background'].inputs[1].default_value = 0; return s, parts

def seen(who):
    """De un punto del modelo a la imagen, en una caja de 100."""
    k, where, (a, b, c) = pose(who); rx = np.array([[1, 0, 0], [0, math.cos(a), -math.sin(a)], [0, math.sin(a), math.cos(a)]]); ry = np.array([[math.cos(b), 0, math.sin(b)], [0, 1, 0], [-math.sin(b), 0, math.cos(b)]]); rz = np.array([[math.cos(c), -math.sin(c), 0], [math.sin(c), math.cos(c), 0], [0, 0, 1]])
    R = rz @ ry @ rx; eye = np.array([0, -AWAY * .995, AWAY * .06]); f = -eye / np.linalg.norm(eye); r = np.cross(f, (0, 0, 1)); r /= np.linalg.norm(r); u = np.cross(r, f)
    def go(p): q = k * (R @ np.array([p[0], -p[2], p[1]])) + where - eye; z = q @ f; return np.array([50 + 250 * (q @ r) / z, 50 - 250 * (q @ u) / z])
    return go
def features(who):
    """El marco de cada ojo y de la boca: el centro y hacia dónde van «a la derecha» y «abajo», en décimas del modelo."""
    go = seen(who); out = []
    for f in who['face']:
        c, n = f.place; u = np.cross((0, 1, 0), n); u /= np.linalg.norm(u); v = np.cross(n, u); a = np.deg2rad(f.turn); u, v = u * np.cos(a) + v * np.sin(a), v * np.cos(a) - u * np.sin(a); e = .02; o = go(c); m = np.concatenate([(go(c + u * e) - o) / e / 10, (go(c - v * e) - o) / e / 10, o])
        d = dict(kind=f.kind, at=[round(float(x), 3) for x in m]); h = dict(f.how); pts = h.pop('pts', None)
        for k in ('rx', 'ry', 'w'):
            if k in h: h[k] = round(h[k] * 10, 3)
        if pts is not None: d['line'] = [[round(float(x), 2) for x in go(p)] for p in pts]
        out.append(dict(d, **h))
    return out

def layers(name, out, side):
    t0 = time.time(); who = personajes.who(name); json.dump(features(who), open(f'{out}/{name}.json', 'w')); s, parts = build(who, side); kinds = [p.mat for p in who['parts']]
    def shot(label, samples=1): s.cycles.samples = samples; s.render.filepath = str(pathlib.Path(f'{out}/{name}-{label}.png').resolve()); bpy.ops.render.render(write_still=True)
    def flat(label, connect):
        for i, o in enumerate(parts):
            m = bpy.data.materials.new('f'); m.use_nodes = True; t = m.node_tree; e = t.nodes.new('ShaderNodeEmission'); connect(t, e, i); t.links.new(e.outputs[0], t.nodes['Material Output'].inputs['Surface']); o.data.materials[0] = m
        shot(label)
    def scaled(t, e, source, k, add): h = t.nodes.new('ShaderNodeVectorMath'); h.operation = 'MULTIPLY_ADD'; h.inputs[1].default_value = (k,) * 3; h.inputs[2].default_value = (add,) * 3; t.links.new(source, h.inputs[0]); t.links.new(h.outputs[0], e.inputs['Color'])
    def depth(t, e, i): d = t.nodes.new('ShaderNodeMath'); d.operation = 'MULTIPLY'; d.inputs[1].default_value = .1; t.links.new(t.nodes.new('ShaderNodeCameraData').outputs['View Z Depth'], d.inputs[0]); t.links.new(d.outputs[0], e.inputs['Color'])
    def ident(t, e, i): e.inputs['Color'].default_value = ((i + 1) / 64, MATS.index(kinds[i]) / 16, 0, 1)
    flat('punto', lambda t, e, i: scaled(t, e, t.nodes.new('ShaderNodeTexCoord').outputs['Object'], .25, .5)); flat('normal', lambda t, e, i: scaled(t, e, t.nodes.new('ShaderNodeNewGeometry').outputs['Normal'], .5, .5)); flat('pieza', ident); flat('fondo', depth)
    for o in parts:
        m = bpy.data.materials.new('w'); m.use_nodes = True; t = m.node_tree; d = t.nodes.new('ShaderNodeBsdfDiffuse'); d.inputs[0].default_value = (1, 1, 1, 1); t.links.new(d.outputs[0], t.nodes['Material Output'].inputs['Surface']); o.data.materials[0] = m
    sun = bpy.data.lights.new('sol', 'SUN'); sun.energy = 3.14159; sun.angle = math.radians(1.5); o = bpy.data.objects.new('sol', sun); s.collection.objects.link(o); o.rotation_euler = Vector((.62, .78, -.92)).to_track_quat('-Z', 'Y').to_euler(); shot('luz', 8)
    print(f'>> {name}: {time.time() - t0:.1f} s', flush=True)

if __name__ == '__main__':
    out, side = sys.argv[1], int(sys.argv[2]); pathlib.Path(out).mkdir(exist_ok=True)
    for name in sys.argv[3:] or personajes.ALL: layers(name, out, side)
