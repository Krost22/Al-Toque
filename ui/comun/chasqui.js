// Chasqui, la mascota: una carpeta con cara, guantes y zapatillas que reacciona a lo que pasa. Solo se mueve mientras tiene algo
// que contar: a los pocos segundos descansa, aunque siga esperando, y entonces no se dibuja nada.

import { html, isWatched, memo, reduced, t, useEffect, useRef } from './core.js';
import { sparkle } from './avatars.js';
import { mix } from './color.js';

const n = v => +v.toFixed(2);
const clamp = (v, low = 0, high = 1) => Math.min(high, Math.max(low, v));
const seg = (time, start, length) => clamp((time - start) / length);
const outCubic = u => 1 - (1 - clamp(u)) ** 3;
const inOut = u => (1 - Math.cos(Math.PI * clamp(u))) / 2;
/** Se pasa un poco y vuelve. */
const bounce = u => {
  u = clamp(u);
  return u === 0 || u === 1 ? u : 1 + 2.7 * (u - 1) ** 3 + 1.7 * (u - 1) ** 2;
};
const { sin, cos, abs, PI, exp } = Math;

// ── Dibujo ──────────────────────────────────────────────────────────────────────

// Frente claro, frente oscuro, tapa de atrás, lado y zapatilla.
const BLUE = ['#52B8FF', '#6A3BF0', '#2D5FEA', '#3B2FC8', '#5A4FF0'];
const GRAY = ['#DCDCE6', '#9A9AB0', '#A8A8BC', '#7C7C92', '#8E8EA4'];
const RED = ['#FFA3A6', '#D93A44', '#E5484D', '#A92F34', '#C2363D'];
const NAVY = '#1C1D4A', PUPIL = '#151A45', WHITE = { fill: '#fff', stroke: '#AEB2F0', 'stroke-width': 0.8 };
const FRONT =
  'M23 40Q23 33 30 33L45 33Q48 33 50 36L51 37.5Q52.5 39 55 39L66 39Q72 39 72 45L72 66Q72 73 65 73L30 73Q23 73 23 66Z';
const SVG = 'http://www.w3.org/2000/svg';

/**
 * Deja en `parent` esas piezas, cada una `[etiqueta, atributos, lo de dentro]`. Aprovecha las que ya están y solo toca lo que
 * cambió: rehacer el dibujo en cada cuadro dejaba miles de piezas de basura y doblaba la memoria de la página.
 */
function place(parent, pieces) {
  pieces.forEach(([tag, attributes, inside], i) => {
    let element = parent.childNodes[i];
    if (element?.localName !== tag) {
      const fresh = document.createElementNS(SVG, tag);
      if (element) element.replaceWith(fresh);
      else parent.append(fresh);
      element = fresh;
      element.drawn = {};
    }
    const before = element.drawn;
    if (before !== attributes) {
      for (const name in attributes) if (before[name] !== attributes[name]) element.setAttribute(name, attributes[name]);
      for (const name in before) if (!(name in attributes)) element.removeAttribute(name);
      element.drawn = attributes;
    }
    if (typeof inside === 'string') element.textContent ||= inside;
    else if (inside) place(element, inside);
  });
  while (parent.childNodes.length > pieces.length) parent.lastChild.remove();
}

const toward = (x, y, degrees, length) => [x + cos((degrees * PI) / 180) * length, y + sin((degrees * PI) / 180) * length];
const ellipse = (x, y, rx, ry, paint) => ['ellipse', { cx: n(x), cy: n(y), rx: n(rx), ry: n(ry), ...paint }];
const stroke = (d, width, color = PUPIL) => ['path', { d, fill: 'none', stroke: color, 'stroke-width': width, 'stroke-linecap': 'round', 'stroke-linejoin': 'round' }];
const curve = (x, y, r, up) =>
  up
    ? `M${n(x - r)} ${n(y + r * 0.4)}Q${n(x)} ${n(y - r * 1.1)} ${n(x + r)} ${n(y + r * 0.4)}`
    : `M${n(x - r)} ${n(y - r * 0.1)}Q${n(x)} ${n(y + r * 0.9)} ${n(x + r)} ${n(y - r * 0.1)}`;

function arm(x, y, degrees, length, bend) {
  const [hx, hy] = toward(x, y, degrees, length), [mx, my] = toward(x, y, degrees, length / 2);
  const a = (degrees * PI) / 180, [px, py] = toward(hx, hy, degrees, 4);
  return [
    stroke(`M${n(x)} ${n(y)}Q${n(mx - sin(a) * 2.2 * bend)} ${n(my + cos(a) * 2.2 * bend)} ${n(hx)} ${n(hy)}`, 3.6, NAVY),
    ellipse(...toward(px, py, degrees - 38, 4.6), 2.5, 2.5, WHITE),
    ellipse(...toward(px, py, degrees + 22, 4.9), 2.5, 2.5, WHITE),
    ellipse(px, py, 5.1, 5.1, WHITE),
    ellipse(hx, hy, 3.2, 3.2, WHITE),
  ];
}

function leg(x, y, degrees, shoe, toe) {
  const [ax, ay] = toward(x, y, degrees, 12), left = ax - 5.5 + toe * 1.5, right = ax + 5.5 + toe * 1.5;
  return [
    stroke(`M${x} ${y}L${n(ax)} ${n(ay)}`, 3.6, NAVY),
    ['path', { d: `M${n(left)} ${n(ay + 2.4)}C${n(left)} ${n(ay - 3.8)} ${n(right)} ${n(ay - 3.8)} ${n(right)} ${n(ay + 2.4)}Z`, fill: shoe }],
    ellipse(ax + toe * 6.4, ay + 1.6, 3.6, 2.9, WHITE),
    ['rect', { x: n(ax - 7.4 + toe * 3), y: n(ay + 2.2), width: 14.8, height: 4.2, rx: 2.1, ...WHITE }],
    ellipse(ax + toe * 0.4, ay - 1.4, 2.6, 1.3, WHITE),
  ];
}

function eye(pose, x, y, right, skin, time) {
  const eyes = pose.eyes === 'wink' ? (right ? 'happy' : 'normal') : pose.eyes;
  if (eyes === 'happy') return [stroke(curve(x, y, 3.6, true), 1.8)];
  if (eyes === 'cross') return [stroke(`M${n(x - 2.6)} ${n(y - 2.6)}l5.2 5.2m0-5.2l-5.2 5.2`, 1.8)];
  if (eyes === 'dizzy') {
    const points = Array.from({ length: 25 }, (_, i) => {
      const u = i / 24, a = time * 9 + right + u * PI * 4;
      return `${n(x + cos(a) * 3.8 * u)} ${n(y + sin(a) * 3.8 * u)}`;
    });
    return [stroke(`M${points.join('L')}`, 1.3)];
  }
  const rx = eyes === 'wide' ? 4.8 : 4.2, ry = (eyes === 'wide' ? 6 : 5.3) * (1 - pose.blink);
  if (ry < 1) return [stroke(curve(x, y, 3.3, false), 1.8)];
  const drawn = [ellipse(x, y, rx, ry, { fill: PUPIL }), ellipse(x + 1.1, y - ry * 0.4, rx * 0.33, rx * 0.33, { fill: '#fff' })];
  // Los párpados, del color de la carpeta, tapan parte del ojo.
  const lid = { focused: right ? [-3, -0.8] : [-0.8, -3], sleepy: [0.4, 0.4], meh: [-1.4, -1.4] }[eyes];
  if (lid) drawn.push(['path', { d: `M${n(x - 6)} ${n(y - 7)}h12v${n(7 + lid[1])}L${n(x - 6)} ${n(y + lid[0])}Z`, fill: skin }]);
  if (eyes === 'worried') {
    const side = right ? -1 : 1;
    drawn.push(stroke(`M${n(x - 3.4 * side)} ${n(y - 7)}L${n(x + 2.6 * side)} ${n(y - 9.2)}`, 1.4));
  }
  return drawn;
}

function mouth(kind, x, y) {
  const at = (dx, dy) => `${n(x + dx)} ${n(y + dy)}`;
  switch (kind) {
    case 'open':
      return [
        ['path', { d: `M${at(-4, -1.6)}Q${at(0, -0.6)} ${at(4, -1.6)}C${at(3.6, 4.6)} ${at(-3.6, 4.6)} ${at(-4, -1.6)}Z`, fill: PUPIL }],
        ellipse(x, y + 2.1, 1.9, 0.9, { fill: '#F06BC8' }),
      ];
    case 'o':
      return [ellipse(x, y + 0.8, 1.8, 2.2, { fill: PUPIL })];
    case 'wobble':
      return [stroke(`M${at(-3.6, 0.6)}Q${at(-1.8, -1.2)} ${at(0, 0.6)}Q${at(1.8, 2.4)} ${at(3.6, 0.6)}`, 1.5)];
    case 'flat':
      return [stroke(`M${at(-2.4, 0.8)}h4.8`, 1.5)];
    default:
      return [stroke(`M${at(-3.4, -0.6)}Q${at(0, 3)} ${at(3.4, -0.6)}`, 1.5)];
  }
}

const group = pieces => ['g', {}, pieces];

function paint(pose, time, id) {
  const other = pose.tint > 0 ? GRAY : RED, k = Math.min(1, abs(pose.tint));
  const [light, dark, back, side, shoe] = BLUE.map((color, i) => (k < 0.01 ? color : mix(color, other[i], k)));
  const middle = mix(light, dark, 0.55), skin = mix(light, dark, 0.45);
  const flip = pose.flip ? -1 : 1, swing = clamp(pose.flap, -1, 1);
  const look = [clamp(pose.look[0], -1, 1) * 1.3, clamp(pose.look[1], -1, 1) * 1.3];
  const stop = (offset, color) => ['stop', { offset, 'stop-color': color }];
  const transform = `translate(${n(50 + pose.x)} ${n(50 + pose.y)}) rotate(${n(flip * pose.turn)}) scale(${n(flip * pose.scale * pose.sx)} ${n(pose.scale * pose.sy)}) translate(-50 -50) rotate(5 50 55)`;
  return [
    ['defs', {}, [['linearGradient', { id, gradientUnits: 'userSpaceOnUse', x1: 23, y1: 33, x2: 72, y2: 73 }, [stop(0, light), stop(0.55, middle), stop(1, dark)]]]],
    ellipse(50 + pose.x * 0.6, 93.5, 24 + Math.min(0, pose.y) * 0.5, 3, { fill: '#4646C8', opacity: 0.16 }),
    ['g', { transform }, [
      ...leg(41, 70, 100 + swing * 16, shoe, -1), ...leg(58, 71, 80 - swing * 16, shoe, 1),
      ...arm(26, 52, -128 + swing * 26, 16.5, -1), ...arm(71, 60, 8 - swing * 18, 13, 1),
      ['rect', { x: 31, y: 19.5, width: 20, height: 9, rx: 3, fill: back }], ['rect', { x: 29, y: 24, width: 47, height: 43, rx: 6, fill: back }],
      ['rect', { x: 66, y: 34, width: 11, height: 34, rx: 5, fill: side }],
      ['rect', { x: 42, y: 28, width: 27, height: 13, rx: 2.5, fill: '#F3F4FF', stroke: '#C9CCF5', 'stroke-width': 0.6 }],
      ['path', { d: FRONT, fill: `url(#${id})`, stroke: '#fff', 'stroke-opacity': 0.31, 'stroke-width': 0.8 }],
      group(eye(pose, 38 + look[0], 53.5 + look[1], 0, skin, time)), group(eye(pose, 59 + look[0], 53.5 + look[1], 1, skin, time)),
      group(mouth(pose.mouth, 48.5 + look[0] * 0.6, 59 + look[1] * 0.6)),
    ]],
  ];
}

// ── Actuación ───────────────────────────────────────────────────────────────────

const REST = { x: 0, y: 0, turn: 0, scale: 1, sx: 1, sy: 1, tint: 0, blink: 0, look: [0, 0], eyes: 'normal', mouth: 'smile', flap: 0 };

function hop(p, time, start, length, height) {
  const u = seg(time, start, length);
  if (u <= 0 || u >= 1) return;
  const stretch = cos(u * PI) * 0.1;
  p.y -= height * 4 * u * (1 - u);
  p.sy *= 1 + stretch;
  p.sx *= 1 - stretch * 0.8;
}

function land(p, time, at) {
  const u = time - at;
  if (u < 0 || u > 0.6) return;
  const squash = exp(-u * 7) * cos(u * 22) * 0.18;
  p.sy *= 1 - squash;
  p.sx *= 1 + squash * 0.9;
}

/** Una vuelta completa en el aire. */
function loop(p, time, start, length, radius) {
  if (time < start) {
    const a = outCubic(time / start);
    p.sy = 1 - 0.14 * a;
    p.sx = 1 + 0.1 * a;
    p.y = 3 * a;
    return;
  }
  const u = seg(time, start, length);
  if (u >= 1) return;
  const angle = inOut(u) * PI * 2;
  p.x = sin(angle) * radius;
  p.y = -(1 - cos(angle)) * radius * 0.9;
  p.turn = (-angle * 180) / PI;
  p.sx = 1 + 0.12 * sin(u * PI);
  p.flap = sin(time * 30) * 0.9;
}

const ACTS = {
  idle(p, time, g) {
    p.y = sin(g * 1.7) * 3;
    p.turn = sin(g * 0.9) * 3;
    p.flap = sin(g * 2.4) * 0.35;
  },
  attentive(p, time, g) {
    p.scale = 1 + 0.14 * bounce(seg(time, 0, 0.4));
    p.y = -abs(sin(g * 8)) * 4;
    p.turn = sin(g * 8) * 5;
    p.flap = sin(g * 14) * 0.8;
    p.eyes = 'wide';
    p.mouth = 'open';
  },
  preparing(p, time, g) {
    p.sx = 1.08;
    p.sy = 0.9;
    p.x = -4 + sin(g * 50) * 0.7;
    p.eyes = 'focused';
    p.mouth = 'flat';
  },
  searching(p, time, g) {
    const a = g * 1.6;
    p.x = cos(a) * 9;
    p.y = sin(a * 2) * 4;
    p.turn = -sin(a) * 14;
    p.flap = sin(g * 6) * 0.6;
    p.look = [cos(g * 0.8), sin(g * 1.3) * 0.5];
  },
  waiting(p, time, g) {
    const phase = g % 0.9, tap = phase < 0.18 ? sin((phase / 0.18) * PI) : 0;
    p.turn = 10 * tap;
    p.y = 2.5 * tap;
    p.sy = 1 - 0.07 * tap;
    p.flap = sin(g * 2.4) * 0.3;
    p.look = [0.9, 0.3];
  },
  sending(p, time, g) {
    // Se echa atrás y sale disparado.
    const back = outCubic(seg(time, 0, 0.22)), shoot = seg(time, 0.22, 0.35), cruise = seg(time, 0.4, 0.5);
    p.x = -6 * back * (1 - bounce(shoot)) + (time < 0.22 ? 0 : sin(shoot * PI) * 6 * (1 - shoot));
    p.sx = time < 0.22 ? 1 - 0.1 * back : 1 + 0.16 * sin(shoot * PI);
    p.sy = time < 0.22 ? 1 + 0.08 * back : 1 - 0.1 * sin(shoot * PI);
    p.y = sin(g * 3) * 3 * cruise;
    p.turn = (-6 + sin(g * 3 + 1) * 4) * cruise;
    p.flap = sin(g * 12) * 0.9;
    p.eyes = 'focused';
    p.look = [1, 0];
  },
  receiving(p, time, g) {
    p.flip = true;
    p.y = sin(g * 2.2) * 3;
    p.turn = sin(g * 1.1) * 4;
    p.flap = sin(g * 5) * 0.5;
    p.look = [0.8, 0.2];
  },
  reconnecting(p, time, g) {
    const a = g * 1.1;
    p.x = cos(a) * 12;
    p.y = sin(a) * 7;
    p.turn = -cos(a) * 18;
    p.flap = sin(g * 3) * 0.4;
    p.eyes = 'worried';
    p.mouth = 'wobble';
  },
  success(p, time, g) {
    loop(p, time, 0.2, 0.65, 14);
    land(p, time, 0.85);
    p.eyes = time < 0.2 ? 'wide' : 'happy';
    p.mouth = time < 0.2 ? 'o' : 'open';
  },
  received(p, time) {
    hop(p, time, 0, 0.55, 14);
    land(p, time, 0.55);
    p.eyes = 'happy';
    p.mouth = 'open';
  },
  rejected(p, time) {
    const tilt = outCubic(seg(time, 0, 0.3)), shrug = seg(time, 0.3, 0.45);
    p.turn = -16 * tilt;
    p.y = 4 * tilt - 3 * sin(shrug * PI);
    p.sy = 1 + 0.1 * sin(shrug * PI);
    p.tint = tilt;
    p.eyes = 'meh';
    p.mouth = 'flat';
  },
  error(p, time) {
    const decay = 1 - seg(time, 0, 0.7);
    p.x = sin(time * 42) * 5 * decay;
    p.turn = sin(time * 42 + 1) * 6 * decay;
    p.tint = -Math.min(1, 0.6 + 0.4 * seg(time, 0, 0.2));
    p.eyes = time < 0.5 ? 'cross' : 'dizzy';
    p.mouth = 'wobble';
  },
  incoming(p, time, g) {
    hop(p, time, 0, 0.45, 12);
    land(p, time, 0.45);
    p.flap = sin(g * 7) * 0.5;
    p.eyes = 'wide';
    p.mouth = 'o';
    p.look = [0, 0.6];
  },
};

/** Cómo queda cada estado cuando se prefiere menos movimiento. */
const STILL = {
  attentive: { scale: 1.1, eyes: 'wide', mouth: 'open' }, preparing: { eyes: 'focused', mouth: 'flat' }, sending: { eyes: 'focused', look: [1, 0] },
  receiving: { flip: true }, reconnecting: { eyes: 'worried', mouth: 'wobble' }, success: { eyes: 'happy', mouth: 'open' },
  received: { eyes: 'happy', mouth: 'open' }, rejected: { turn: -16, tint: 1, eyes: 'meh', mouth: 'flat' },
  error: { tint: -1, eyes: 'cross', mouth: 'wobble' }, incoming: { eyes: 'wide', mouth: 'o' }, waiting: { look: [0.9, 0.3] },
};

/** Cuánto dura lo que se ve una sola vez. Lo demás se repite hasta que se cansa. */
const ONCE = { success: 1.6, received: 1.3, rejected: 1 };
const TIRES = 9, SETTLES = 1.5;
/** Lo que se mueve poco no necesita más cuadros por segundo, y cada uno cuesta. */
const FRAME = 1 / 30;

/** Lo que lo rodea: `[detrás, delante]`. */
function around(state, time, g, live) {
  if (state === 'searching' && live) {
    return [[0, 0.5].map(o => {
      const u = (g * 0.55 + o) % 1;
      return ['circle', { cx: 50, cy: 50, r: n(18 + u * 34), fill: 'none', stroke: '#7C7CFF', 'stroke-opacity': n((1 - u) * 0.45 * live), 'stroke-width': 1.4 }];
    }), []];
  }
  if (state === 'sending' && time > 0.3 && live) {
    return [[0, 1, 2].map(i => {
      const u = (g * 1.8 + i * 0.33) % 1, y = n(44 + i * 9 + sin(g * 3) * 3), x = n(26 - u * 26);
      return ['path', { d: `M${x} ${y}h10`, stroke: '#8F8FFF', 'stroke-opacity': n((1 - u) * 0.8), 'stroke-width': 2.2, 'stroke-linecap': 'round' }];
    }), []];
  }
  if (state === 'incoming') {
    const size = 24 * bounce(seg(time, 0, 0.35)) * (1 + sin(g * 6) * 0.06);
    return [[], [['text', { x: 77, y: 13, 'font-size': n(size), 'font-weight': 900, fill: '#F2B705', 'text-anchor': 'middle', 'dominant-baseline': 'central', transform: 'rotate(10 77 13)' }, '!']]];
  }
  if (state === 'waiting') {
    return [[], [0, 1, 2].map(i => {
      const a = 0.35 + 0.65 * Math.max(0, sin(g * 5 - i * 0.7));
      return ellipse(70 + i * 7, 16 - a * 2, 2.4, 2.4, { fill: '#8F8FFF', opacity: n(a) });
    })];
  }
  if (state === 'success' || state === 'received') {
    const u = seg(time, state === 'success' ? 0.8 : 0.45, 0.9);
    if (u <= 0 || u >= 1) return [[], []];
    return [[], Array.from({ length: 12 }, (_, i) => {
      const a = i * 0.5236 + 0.4, far = outCubic(u) * (34 + (i % 3) * 7);
      const x = 50 + cos(a) * far, y = 46 + sin(a) * far + u * u * 14;
      return ['path', { d: sparkle(x, y, 3.6 * sin(u * PI)), fill: ['#FFD166', '#8F8FFF', '#FF8FB1', '#7BE0B0'][i % 4] }];
    })];
  }
  return [[], []];
}

let actors = 0;

class Actor {
  constructor(svg) {
    this.svg = svg;
    this.id = `chasqui-${++actors}`;
    this.state = 'idle';
    this.start = this.now();
    this.blinkAt = -9;
    this.wake = setInterval(() => this.whim(), 2400);
    this.pointer = event => {
      const box = svg.getBoundingClientRect(), dx = event.clientX - box.x - box.width / 2, dy = event.clientY - box.y - box.height / 2;
      const far = Math.hypot(dx, dy) || 1, reach = Math.min(1, far / (box.width * 1.5));
      this.gaze = [(dx / far) * reach, (dy / far) * reach];
      if (this.state === 'idle') this.request();
    };
    addEventListener('pointermove', this.pointer, { passive: true });
    this.request();
  }

  now() {
    return performance.now() / 1000;
  }

  play(state) {
    if (state === this.state) return;
    this.state = ACTS[state] ? state : 'idle';
    this.start = this.now();
    this.request();
  }

  /** En reposo: parpadear o dar un saltito de vez en cuando. */
  whim() {
    if (!isWatched() || !this.svg.isConnected || Math.random() < 0.35) return;
    this.blinkAt = this.now();
    if (this.state === 'idle' && Math.random() < 0.12) this.hopAt = this.now();
    this.request();
  }

  request() {
    this.frame ||= requestAnimationFrame(() => {
      this.frame = 0;
      if (this.now() - (this.drawn ?? -1) < FRAME * 0.9) this.request();
      else this.draw();
    });
  }

  draw() {
    const g = this.now(), time = g - this.start, still = reduced(), lasts = ONCE[this.state] ?? TIRES;
    this.drawn = g;
    const pose = { ...REST, look: this.gaze || REST.look };
    // Al cansarse vuelve a su sitio poco a poco. Lo que pasa una sola vez se queda como terminó.
    const live = ONCE[this.state] ? 1 : 1 - inOut(seg(time, TIRES - SETTLES, SETTLES));
    if (still) Object.assign(pose, STILL[this.state]);
    else {
      ACTS[this.state](pose, time, g);
      for (const part of ['x', 'y', 'turn', 'flap']) pose[part] *= live;
      for (const part of ['scale', 'sx', 'sy']) pose[part] = 1 + (pose[part] - 1) * live;
    }
    const blink = g - this.blinkAt, jump = g - (this.hopAt ?? -9);
    if (blink < 0.15) pose.blink = sin((blink / 0.15) * PI);
    if (this.state === 'idle' && jump < 0.9) {
      hop(pose, jump, 0, 0.5, 9);
      land(pose, jump, 0.5);
      pose.eyes = 'wink';
    }
    const [behind, front] = still ? [[], []] : around(this.state, time, g, live);
    place(this.svg, [group(behind), ...paint(pose, g, this.id), group(front)]);
    const moving = !still && (time < lasts || blink < 0.15 || jump < 0.9);
    if (moving && !document.hidden && this.svg.isConnected) this.request();
  }

  stop() {
    clearInterval(this.wake);
    cancelAnimationFrame(this.frame);
    removeEventListener('pointermove', this.pointer);
  }
}

const describe = state =>
  ({
    searching: t('Chasqui busca compañeros', 'Chasqui is looking for teammates'),
    waiting: t('Chasqui espera la respuesta', 'Chasqui is waiting for an answer'),
    sending: t('Chasqui está enviando', 'Chasqui is sending'),
    receiving: t('Chasqui está recibiendo', 'Chasqui is receiving'),
    reconnecting: t('Chasqui intenta reconectar', 'Chasqui is reconnecting'),
    success: t('Envío completado', 'Transfer complete'),
    received: t('Archivos recibidos', 'Files received'),
    rejected: t('Envío rechazado', 'Transfer declined'),
    error: t('Hubo un problema', 'Something went wrong'),
    incoming: t('Llega una solicitud', 'A request is arriving'),
  })[state] || 'Chasqui';

/** Estados: idle, attentive, preparing, searching, waiting, sending, receiving, reconnecting, success, received, rejected, error e incoming. */
export const Chasqui = memo(({ state = 'idle', size = 120 }) => {
  const svg = useRef(), actor = useRef();
  useEffect(() => {
    actor.current = new Actor(svg.current);
    return () => actor.current.stop();
  }, []);
  useEffect(() => actor.current.play(state), [state]);
  return html`<svg ref=${svg} class="chasqui" viewBox="0 0 100 100" width=${size} height=${size} role="img" aria-label=${describe(state)} />`;
});
