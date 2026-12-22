// El cordel: lo que llevaba un chasqui era un quipu, y aquí cada envío es un cordel que se va anudando. Un nudo por archivo; lo
// ya enviado se ve tenso y con color, lo que falta queda pálido.

import { cls, html, memo } from './core.js';

const MOST = 18;

/** Dónde va cada nudo, de 0 a 1. Con muchísimos archivos se reparten unos cuantos. */
function knots(files) {
  const count = Math.max(1, Math.min(MOST, files || 1));
  return Array.from({ length: count }, (_, i) => (i + 1) / count);
}

/** `state`: run, wait (sin avance todavía), pause, done o fail. */
export const Cord = memo(({ progress = 0, files = 1, state = 'run', label }) => {
  const done = state === 'done' ? 1 : Math.min(1, Math.max(0, progress));
  const percent = Math.round(done * 100);
  return html`<div class=${cls('cord', `is-${state}`)} role="progressbar" aria-label=${label} aria-valuemin="0" aria-valuemax="100"
    aria-valuenow=${state === 'wait' ? undefined : percent}>
    <span class="cord-thread" />
    <span class="cord-thread done" style=${{ clipPath: `inset(-4px ${100 - done * 100}% -4px 0)` }} />
    ${knots(files).map(at => html`<i class=${cls('knot', done >= at - 0.0005 && 'tied')} style=${{ left: `${at * 100}%` }} />`)}
  </div>`;
});
