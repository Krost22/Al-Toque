// Los avatares: cada persona es un personaje sobre una ficha de su color. El cuerpo se dibuja una vez; la cara va aparte
// para que parpadear o cambiar de humor no obligue a repintarlo todo.

import { cls, html, isWatched, memo, reduced, useEffect, useLayoutEffect, useRef, useState } from './core.js';
import { CHARACTERS } from './characters.js';
import { lighten, rgb, shadowOf } from './color.js';

export const INITIAL = 'inicial';
export const AVATARS = [...Object.keys(CHARACTERS), INITIAL];
export const NEUTRAL = '#6C6890';
const INK = '#24222B';

// ── Tintas compartidas ──────────────────────────────────────────────────────────
// Los degradados se guardan una sola vez para toda la página, uno por color.

const defs = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
defs.setAttribute('width', '0');
defs.setAttribute('height', '0');
defs.setAttribute('aria-hidden', 'true');
defs.setAttribute('class', 'ink');
defs.innerHTML = `
  <filter id="av-shadow" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="2.6"/></filter>
  <radialGradient id="av-light" cx="0" cy="0" r="1" gradientTransform="translate(.3 .12) scale(.7 .6)">
    <stop offset="0" stop-color="#fff" stop-opacity=".34"/><stop offset="1" stop-color="#fff" stop-opacity="0"/>
  </radialGradient>
  <radialGradient id="av-light-soft" cx="0" cy="0" r="1" gradientTransform="translate(.3 .12) scale(.7 .6)">
    <stop offset="0" stop-color="#fff" stop-opacity=".18"/><stop offset="1" stop-color="#fff" stop-opacity="0"/>
  </radialGradient>`;
document.body.prepend(defs);

const inks = new Set();

function ink(color, soft) {
  const id = `av-${color.slice(1)}${soft ? 's' : ''}`;
  if (!inks.has(id)) {
    inks.add(id);
    const edge = lighten(color, -0.35);
    defs.insertAdjacentHTML('beforeend', `
      <linearGradient id="${id}" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stop-color="${lighten(color, soft ? 0.03 : 0.05)}"/><stop offset=".45" stop-color="${color}"/>
        <stop offset="1" stop-color="${lighten(color, soft ? -0.05 : -0.09)}"/>
      </linearGradient>
      <radialGradient id="${id}e" cx="0" cy="0" r="1" gradientTransform="translate(.42 .34) scale(.78 .8)">
        <stop offset=".62" stop-color="${edge}" stop-opacity="0"/>
        <stop offset="1" stop-color="${edge}" stop-opacity="${soft ? 0.18 : 0.32}"/>
      </radialGradient>`);
  }
  return id;
}

// ── Cuerpo ──────────────────────────────────────────────────────────────────────

function Layer({ layer, shadow }) {
  const { d, c, p = 'body', w, at, turn, wag, phase = 0, bob } = layer;
  let shape;
  if (p === 'line') {
    shape = html`<path d=${d} fill="none" stroke=${c} stroke-width=${w} stroke-linecap="round" stroke-linejoin="round" />`;
  } else if (p === 'flat') {
    shape = html`<path d=${d} fill=${c} />`;
  } else {
    const soft = p === 'soft', id = ink(c, soft);
    shape = html`
      ${!soft && html`<path d=${d} fill=${shadow} opacity=".45" transform="translate(0 3.5)" filter="url(#av-shadow)" />`}
      <path d=${d} fill="url(#${id})" />
      <path d=${d} fill="url(#av-light${soft ? '-soft' : ''})" />
      <path d=${d} fill="url(#${id}e)" />`;
  }
  if (wag) {
    const style = { '--wag': `${wag}deg`, transformOrigin: `${at[0]}px ${at[1]}px`, animationDelay: `${-phase}s` };
    shape = html`<g class="wag" style=${style}>${shape}</g>`;
  }
  if (bob) shape = html`<g class="bob" style=${{ '--bob': `${bob}px`, animationDelay: `${-phase}s` }}>${shape}</g>`;
  return turn ? html`<g transform="rotate(${turn} ${at[0]} ${at[1]})">${shape}</g>` : html`<g>${shape}</g>`;
}

const Body = memo(({ id, color }) => {
  const shadow = shadowOf(color);
  return html`<svg class="avatar-body" viewBox="0 0 100 100" aria-hidden="true">
    ${CHARACTERS[id].layers.map(layer => html`<${Layer} layer=${layer} shadow=${shadow} />`)}
  </svg>`;
});

// ── Cara ────────────────────────────────────────────────────────────────────────

const n = v => +v.toFixed(2);
const arc = (x, y, r, up) =>
  up
    ? `M${n(x - r)} ${n(y + r * 0.35)}Q${n(x)} ${n(y - r * 1.15)} ${n(x + r)} ${n(y + r * 0.35)}`
    : `M${n(x - r)} ${n(y - r * 0.1)}Q${n(x)} ${n(y + r * 0.95)} ${n(x + r)} ${n(y - r * 0.1)}`;
const heart = (x, y, r) =>
  `M${n(x)} ${n(y + r * 0.9)}C${n(x - r * 1.4)} ${n(y + r * 0.1)} ${n(x - r * 1.1)} ${n(y - r * 1.1)} ${n(x)} ${n(y - r * 0.45)}` +
  `C${n(x + r * 1.1)} ${n(y - r * 1.1)} ${n(x + r * 1.4)} ${n(y + r * 0.1)} ${n(x)} ${n(y + r * 0.9)}Z`;
export const sparkle = (x, y, r) =>
  Array.from({ length: 8 }, (_, i) => {
    const a = (i * Math.PI) / 4, d = i % 2 ? r * 0.32 : r;
    return `${i ? 'L' : 'M'}${n(x + Math.cos(a) * d)} ${n(y + Math.sin(a) * d)}`;
  }).join('') + 'Z';
const isDark = hex => {
  const [r, g, b] = rgb(hex);
  return r * 0.3 + g * 0.59 + b * 0.11 < 128;
};

function Eye({ face, at: [x, y], mood, left }) {
  const r = face.size, color = face.eyeInk || INK, tall = face.eyeTall || 1.15;
  const line = { fill: 'none', stroke: color, 'stroke-width': n(r * 0.5), 'stroke-linecap': 'round' };
  if (mood === 'happy' || mood === 'excited' || (mood === 'wink' && !left)) {
    return html`<path d=${arc(x, y, r, true)} ...${line} />
      ${mood === 'excited' && html`<path d=${sparkle(x + r * 0.9, y - r * 1.5, r * 0.65)} fill="#FFD166" />`}`;
  }
  if (mood === 'sleepy') return html`<path d=${arc(x, y, r, false)} ...${line} />`;
  if (mood === 'love') return html`<path d=${heart(x, y, r * 1.15)} fill="#FF4F74" />`;
  if (mood === 'dizzy') {
    const k = r * 0.8;
    return html`<path d="M${n(x - k)} ${n(y - k)}l${n(2 * k)} ${n(2 * k)}m0 ${n(-2 * k)}l${n(-2 * k)} ${n(2 * k)}" ...${line} />`;
  }
  const big = mood === 'surprised' ? 1.25 : mood === 'focused' ? 0.9 : 1;
  const rx = r * 0.86 * big, ry = r * tall * big * (mood === 'focused' ? 0.75 : 1);
  const white = isDark(color) ? 1 : 0.8, dir = left ? 1 : -1;
  return html`<g class="eye" style=${{ transformOrigin: `${x}px ${y}px` }}>
    ${face.eyeWhite && html`<circle cx=${x} cy=${y} r=${n(face.eyeWhiteSize * (mood === 'surprised' ? 1.08 : 1))} fill=${face.eyeWhite} />`}
    <g class="pupil">
      <ellipse cx=${x} cy=${y} rx=${n(rx)} ry=${n(ry)} fill=${color} />
      <circle cx=${n(x + rx * 0.32)} cy=${n(y - ry * 0.38)} r=${n(r * 0.3 * big)} fill="#fff" opacity=${white} />
    </g>
    ${mood === 'sad' && html`<path d="M${n(x - dir * r * 1.1)} ${n(y - r * 1.7)}L${n(x + dir * r * 0.7)} ${n(y - r * 2.3)}" ...${line} />`}
  </g>`;
}

function Mouth({ face, mood }) {
  if (face.style === 'none') return null;
  const [x, y] = face.mouth, w = face.width, color = face.mouthInk || INK;
  const at = (dx, dy) => `${n(x + w * dx)} ${n(y + w * dy)}`;
  if (mood === 'happy' || mood === 'excited' || mood === 'love') {
    const open = mood === 'excited' ? 1.15 : 1;
    return html`<path d="M${at(-0.55, -0.12)}C${at(-0.45, 0.75 * open)} ${at(0.45, 0.75 * open)} ${at(0.55, -0.12)}Z" fill=${color} />
      <ellipse cx=${x} cy=${n(y + w * 0.32 * open)} rx=${n(w * 0.24)} ry=${n(w * 0.12)} fill="#FF868C" />`;
  }
  if (mood === 'surprised') return html`<ellipse cx=${x} cy=${n(y + w * 0.12)} rx=${n(w * 0.2)} ry=${n(w * 0.27)} fill=${color} />`;
  if (mood === 'sleepy') return html`<ellipse cx=${x} cy=${n(y + w * 0.1)} rx=${n(w * 0.13)} ry=${n(w * 0.11)} fill=${color} />`;
  const d =
    mood === 'sad' ? `M${at(-0.42, 0.28)}Q${at(0, -0.22)} ${at(0.42, 0.28)}`
    : mood === 'dizzy' ? `M${at(-0.5, 0.1)}Q${at(-0.25, -0.2)} ${at(0, 0.1)}Q${at(0.25, 0.4)} ${at(0.5, 0.1)}`
    : mood === 'focused' ? `M${at(-0.25, 0.1)}L${at(0.25, 0.1)}`
    : face.style === 'cat' ? `M${at(-0.5, -0.05)}Q${at(-0.25, 0.38)} ${at(0, -0.02)}Q${at(0.25, 0.38)} ${at(0.5, -0.05)}`
    : `M${at(-0.5, 0)}Q${at(0, 0.5)} ${at(0.5, 0)}`;
  return html`<path d=${d} fill="none" stroke=${color} stroke-width=${n(Math.max(1.6, face.size * 0.42))} stroke-linecap="round" stroke-linejoin="round" />`;
}

const Face = memo(({ id, mood }) => {
  const face = CHARACTERS[id].face, r = face.size;
  const dx = (face.right[0] - face.left[0]) * 0.14, alpha = face.blushAlpha ?? 0.42;
  const blush = ['happy', 'love', 'excited'].includes(mood) ? Math.min(0.75, alpha * 1.5) : alpha;
  return html`<svg class="avatar-face" viewBox="0 0 100 100" aria-hidden="true">
    ${[[face.left, -dx], [face.right, dx]].map(
      ([eye, side]) => html`<ellipse cx=${n(eye[0] + side)} cy=${n(eye[1] + r * 2)} rx=${n(r * 1.15)} ry=${n(r * 0.62)}
        fill=${face.blush || '#FF8FA3'} opacity=${n(blush)} />`,
    )}
    <g class="eyes">
      <${Eye} face=${face} at=${face.left} mood=${mood} left />
      <${Eye} face=${face} at=${face.right} mood=${mood} />
    </g>
    <${Mouth} face=${face} mood=${mood} />
  </svg>`;
});

// ── Vida ────────────────────────────────────────────────────────────────────────
// Un solo temporizador para todos: de vez en cuando uno parpadea, mira a un lado o mueve las orejas. Entre gesto y gesto no
// se dibuja nada, y si nadie está mirando, tampoco hay gestos.

const living = new Set();
let timer = 0;

function gesture(element, name, ms) {
  element.classList.add(name);
  setTimeout(() => element.classList.remove(name), ms);
}

function live() {
  timer = 0;
  if (!living.size) return;
  if (isWatched()) {
    const all = [...living], one = all[Math.floor(Math.random() * all.length)], dice = Math.random();
    if (dice < 0.7) gesture(one, 'blink', 140);
    else if (dice < 0.8) gesture(one, 'look-left', 900);
    else if (dice < 0.9) gesture(one, 'look-right', 900);
    else gesture(one, 'wagging', 1100);
  }
  timer = setTimeout(live, (1500 + Math.random() * 5000) / Math.min(3, 1 + living.size / 8));
}

function useLife(ref, awake) {
  useEffect(() => {
    if (!awake) return undefined;
    const element = ref.current;
    living.add(element);
    timer ||= setTimeout(live, 900);
    return () => living.delete(element);
  }, [awake]);
}

const COLORS = ['#FFD166', '#A3A3FF', '#FF8FB1', '#7BE0B0'];

/** Destellos que salen de la ficha cuando algo termina bien. */
const Sparkles = () => html`<svg class="sparkles" viewBox="0 0 100 100" aria-hidden="true">
  ${Array.from({ length: 10 }, (_, i) => {
    const a = (i / 10) * Math.PI * 2 + 0.3;
    const style = { '--dx': `${Math.cos(a) * 78}px`, '--dy': `${Math.sin(a) * 78}px`, animationDelay: `${(i % 2) * 0.12}s` };
    return html`<path d=${sparkle(50, 50, 7)} fill=${COLORS[i % 4]} style=${style} />`;
  })}
</svg>`;

/**
 * `id` es el personaje; `asleep`, que no está conectado; `target`, que se le están por soltar archivos encima; `cheer`, un
 * número que al cambiar lo hace celebrar.
 */
export const Avatar = memo(({ id, color = NEUTRAL, name = '', size = 48, mood = 'idle', asleep, target, cheer = 0, portrait, class: extra }) => {
  const ref = useRef(), first = useRef(cheer), [missing, setMissing] = useState();
  const photo = portrait !== missing && portrait, known = !photo && !!CHARACTERS[id];
  const shown = asleep ? 'sleepy' : target ? 'excited' : mood;
  useLife(ref, known && !asleep && size >= 28);
  useLayoutEffect(() => {
    if (cheer === first.current || reduced()) return;
    first.current = cheer;
    const { classList } = ref.current;
    classList.remove('cheer');
    void ref.current.offsetWidth;
    classList.add('cheer');
    setTimeout(() => classList.remove('cheer'), 1400);
  }, [cheer]);
  const tile = `radial-gradient(75% 60% at 30% 5%, rgb(255 255 255 / .18), transparent), linear-gradient(160deg, ${lighten(color, 0.07)}, ${color} 55%, ${lighten(color, -0.06)})`;
  return html`<span ref=${ref} class=${cls('avatar', asleep && 'asleep', target && 'target', extra)} style=${{ '--size': `${size}px` }}>
    <span class="avatar-tile" style=${{ background: tile }}>
      ${photo ? html`<img class="avatar-photo" src=${`/portrait/${photo}`} alt="" draggable="false" onError=${() => setMissing(photo)} />`
        : known
        ? html`<span class="avatar-character"><${Body} id=${id} color=${color} /><${Face} id=${id} mood=${shown} /></span>`
        : html`<b class="avatar-letter">${[...(name.trim() || '?')][0].toUpperCase()}</b>`}
    </span>
    ${cheer !== 0 && html`<${Sparkles} />`}
  </span>`;
});
