// Los avatares: cada persona es un personaje de cómic sobre una ficha de su color. El cuerpo es una imagen; los ojos y la boca
// se dibujan encima, con la inclinación de la cara, para que parpadee o cambie de humor.

import { cls, html, isWatched, memo, reduced, useEffect, useLayoutEffect, useRef, useState } from './core.js';
import { FACES } from './caras.js';
import { CHARACTERS } from './characters.js';

export const INITIAL = 'inicial';
export const AVATARS = [...Object.keys(CHARACTERS), INITIAL];
export const NEUTRAL = '#6C6890';
const INK = '#211A2C';

// ── Cara ────────────────────────────────────────────────────────────────────────
// Cada ojo y la boca se dibujan en su propio marco: el centro en 0,0 y una unidad de unos 4 puntos de los 100 de la ficha.

const n = v => +v.toFixed(2);
const heart = r => `M0 ${n(r)}C${n(-r * 1.5)} ${n(r * 0.1)} ${n(-r * 1.15)} ${n(-r * 1.1)} 0 ${n(-r * 0.4)}C${n(r * 1.15)} ${n(-r * 1.1)} ${n(r * 1.5)} ${n(r * 0.1)} 0 ${n(r)}Z`;
export const sparkle = (x, y, r) =>
  Array.from({ length: 8 }, (_, i) => {
    const a = (i * Math.PI) / 4, d = i % 2 ? r * 0.32 : r;
    return `${i ? 'L' : 'M'}${n(x + Math.cos(a) * d)} ${n(y + Math.sin(a) * d)}`;
  }).join('') + 'Z';

function Eye({ face, at, mood, left }) {
  const { rx, ry, glow, ink = INK, lid = ink } = face, r = (rx + ry) / 2, side = left ? 1 : -1;
  const line = { fill: 'none', stroke: lid, 'stroke-width': n(r * 0.46), 'stroke-linecap': 'round', 'stroke-linejoin': 'round' };
  const place = shape => html`<g transform="matrix(${at.join(' ')})">${shape}</g>`;
  if (mood === 'happy' || mood === 'excited' || (mood === 'wink' && !left)) {
    return place(html`<path d="M${n(-r)} ${n(r * 0.45)}Q0 ${n(-r * 1.35)} ${n(r)} ${n(r * 0.45)}" ...${line} />`);
  }
  if (mood === 'sleepy') return place(html`<path d="M${n(-r)} 0Q0 ${n(r)} ${n(r)} 0" ...${line} />`);
  if (mood === 'love') return place(html`<path d=${heart(r * 1.15)} fill="#FF3F68" stroke=${glow ? 'none' : lid} stroke-width=${n(r * 0.2)} stroke-linejoin="round" />`);
  if (mood === 'dizzy') {
    const k = n(r * 0.75);
    return place(html`<path d="M${-k} ${-k}L${k} ${k}M${k} ${-k}L${-k} ${k}" ...${line} />`);
  }
  const big = mood === 'surprised' ? 1.2 : 1, w = rx * big, h = ry * big, dot = Math.min(w, h);
  return place(html`<g class="eye">
      ${glow
        ? html`<rect x=${n(-w)} y=${n(-h)} width=${n(w * 2)} height=${n(h * 2)} rx=${n(w)} fill=${ink} />`
        : html`<ellipse rx=${n(w)} ry=${n(h)} fill=${ink} />
          <circle cx=${n(-w * 0.32)} cy=${n(-h * 0.36)} r=${n(dot * 0.34)} fill="#fff" />
          <circle cx=${n(w * 0.32)} cy=${n(h * 0.4)} r=${n(dot * 0.16)} fill="#fff" />`}
    </g>
    ${mood === 'sad' && html`<path d="M${n(-side * r * 1.1)} ${n(-r * 1.55)}L${n(side * r * 0.75)} ${n(-r * 2.05)}" ...${line} />`}
    ${mood === 'focused' && html`<path d="M${n(-side * r * 1.05)} ${n(-r * 1.75)}L${n(side * r * 0.95)} ${n(-r * 1.4)}" ...${line} />`}`);
}

function Mouth({ face, mood }) {
  const { mouth, w, line, glow, mouthInk = INK } = face;
  if (!mouth) return null;
  const at = (x, y) => `${n(w * x)} ${n(w * y)}`;
  const place = shape => html`<g transform="matrix(${mouth.join(' ')})">${shape}</g>`;
  const stroke = { fill: 'none', stroke: mouthInk, 'stroke-linecap': 'round', 'stroke-linejoin': 'round' };
  const thin = { ...stroke, 'stroke-width': 0.46 };
  const open = (k, high = 0.8) => {
    const mouth = `M${at(-0.5 * k, -0.16)}Q${at(0, -0.04)} ${at(0.5 * k, -0.16)}C${at(0.5 * k, high * k)} ${at(-0.5 * k, high * k)} ${at(-0.5 * k, -0.16)}Z`;
    return html`<path d=${mouth} fill=${glow ? mouthInk : '#5E1B33'} stroke=${mouthInk} stroke-width=".36" stroke-linejoin="round" />
      ${!glow && html`<ellipse cy=${n(w * high * k * 0.42)} rx=${n(w * k * 0.22)} ry=${n(w * high * k * 0.13)} fill="#FF7F93" />`}`;
  };
  if (mood === 'happy' || mood === 'love') return place(open(0.95));
  if (mood === 'excited') return place(open(1.1, 0.9));
  if (mood === 'surprised') return place(html`<ellipse cy=${n(w * 0.12)} rx=${n(w * 0.17)} ry=${n(w * 0.23)} fill=${glow ? mouthInk : '#5E1B33'} stroke=${mouthInk} stroke-width=".36" />`);
  if (mood === 'sleepy') return place(html`<ellipse cy=${n(w * 0.06)} rx=${n(w * 0.12)} ry=${n(w * 0.1)} fill=${mouthInk} />`);
  if (mood === 'sad') return place(html`<path d="M${at(-0.32, 0.18)}Q${at(0, -0.2)} ${at(0.32, 0.18)}" ...${thin} />`);
  if (mood === 'dizzy') return place(html`<path d="M${at(-0.42, 0.06)}Q${at(-0.21, -0.2)} ${at(0, 0.06)}T${at(0.42, 0.06)}" ...${thin} />`);
  if (mood === 'focused') return place(html`<path d="M${at(-0.2, 0.03)}L${at(0.2, 0.03)}" ...${thin} />`);
  return line ? html`<path d=${line} ...${stroke} stroke-width="1.75" />` : place(open(0.72));
}

const Face = memo(({ id, mood }) => {
  const face = FACES[id];
  return html`<svg class="avatar-face" viewBox="0 0 100 100" aria-hidden="true">
    <g class="eyes">
      <${Eye} face=${face} at=${face.eyes[0]} mood=${mood} left />
      <${Eye} face=${face} at=${face.eyes[1]} mood=${mood} />
    </g>
    <${Mouth} face=${face} mood=${mood} />
  </svg>`;
});

// ── Vida ────────────────────────────────────────────────────────────────────────
// Un solo temporizador para todos: de vez en cuando uno parpadea, mira a un lado o se balancea. Entre gesto y gesto no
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
    else gesture(one, 'sway', 1200);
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
  return html`<span ref=${ref} class=${cls('avatar', asleep && 'asleep', target && 'target', extra)} style=${{ '--size': `${size}px` }}>
    <span class="avatar-tile" style=${{ backgroundColor: color }}>
      ${photo ? html`<img class="avatar-photo" src=${`/portrait/${photo}`} alt="" draggable="false" onError=${() => setMissing(photo)} />`
        : known
        ? html`<span class="avatar-character"><img src=${`/comun/personajes/${id}.webp`} alt="" draggable="false" /><${Face} id=${id} mood=${shown} /></span>`
        : html`<b class="avatar-letter">${[...(name.trim() || '?')][0].toUpperCase()}</b>`}
    </span>
    ${cheer !== 0 && html`<${Sparkles} />`}
  </span>`;
});
