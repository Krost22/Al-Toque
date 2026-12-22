// El día como un quipu: el cordel principal son las horas y de él cuelga un cordel por cada rato con envíos. Cada nudo es un envío, su
// color dice cómo terminó, y cuanto más pesó, más largo cuelga.

import { cls, html, t, useLayoutEffect, useRef, useState } from '/comun/core.js';
import { bytes, clock, count, plural, some } from '/comun/format.js';

const HOUR = 3_600_000;
const MOST = 7;

export const envios = n => plural(n, t('envío', 'transfer'), t('envíos', 'transfers'));

/** ok, bad, store o live: de aquí sale el color del nudo. */
export const outcome = record =>
  record.result === 'active' ? 'live' : record.store ? 'store' : record.result === 'ok' ? 'ok' : 'bad';

function useWidth() {
  const ref = useRef(), [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const watcher = new ResizeObserver(([entry]) => setWidth(Math.round(entry.contentRect.width)));
    watcher.observe(ref.current);
    return () => watcher.disconnect();
  }, []);
  return [ref, width];
}

function Note({ group, at }) {
  const shown = group.records.slice(0, 4), left = group.records.length - shown.length;
  return html`<div class=${cls('quipu-note', at > 0.6 && 'left')} role="tooltip">
    ${shown.map(
      r => html`<p><i class=${`dot ${outcome(r)}`} /><span class="num soft">${clock(r.started)}</span>
        <span>${r.from.name} ${t('a', 'to')} ${r.to.name}: ${some(r.names, 1)}</span></p>`,
    )}
    ${left > 0 && html`<p class="soft">${t(`y ${count(left)} más`, `and ${count(left)} more`)}</p>`}
  </div>`;
}

export function Quipu({ records }) {
  const [ref, width] = useWidth(), [open, setOpen] = useState(-1);
  const midnight = new Date().setHours(0, 0, 0, 0), now = (Date.now() - midnight) / HOUR;
  const hours = records.map(r => (new Date(r.started) - midnight) / HOUR);
  const first = Math.floor(Math.min(8, now, ...hours)), last = Math.ceil(Math.max(18, now + 0.5)), span = last - first;
  const cells = Math.max(6, Math.floor(width / 24)), groups = new Map();
  records.forEach((record, i) => {
    const cell = Math.min(cells - 1, Math.max(0, Math.floor(((hours[i] - first) / span) * cells)));
    if (!groups.has(cell)) groups.set(cell, { cell, records: [], bytes: 0 });
    const group = groups.get(cell);
    group.records.push(record);
    group.bytes += record.transferred;
  });
  const step = [1, 2, 3, 4, 6].find(s => (width / span) * s >= 44) || 6;
  const marks = Array.from({ length: span + 1 }, (_, i) => first + i).filter(h => h % step === 0 && h > first && h < last);
  return html`<div class="quipu" ref=${ref}>
    <div class="quipu-hours num" aria-hidden="true">
      ${marks.map(h => html`<span style=${{ left: `${((h - first) / span) * 100}%` }}>${h}</span>`)}
    </div>
    <div class="quipu-main"><span style=${{ width: `${((now - first) / span) * 100}%` }} /></div>
    <div class="quipu-cords">
      ${width > 0 &&
      [...groups.values()].sort((a, b) => a.cell - b.cell).map((group, i) => {
        const at = (group.cell + 0.5) / cells, knots = group.records.slice(-MOST), more = group.records.length - knots.length;
        const length = Math.max(knots.length * 13 + 16, Math.min(132, 24 + 9.5 * Math.log2(1 + group.bytes / 1_048_576)));
        const label = `${clock(group.records[0].started)}, ${envios(group.records.length)}, ${bytes(group.bytes)}`;
        return html`<button type="button" key=${group.cell} class="pendant" aria-label=${label} aria-expanded=${open === group.cell}
          style=${{ left: `${at * 100}%`, height: `${length}px`, '--i': i }} onPointerEnter=${() => setOpen(group.cell)} onPointerLeave=${() => setOpen(-1)}
          onFocus=${() => setOpen(group.cell)} onBlur=${() => setOpen(-1)}>
          <span class="pendant-thread" />
          ${knots.map((r, k) => html`<i class=${`knot-on ${outcome(r)}`} style=${{ bottom: `${8 + (knots.length - 1 - k) * 13}px` }} />`)}
          ${more > 0 && html`<span class="pendant-more num">+${count(more)}</span>`}
          ${open === group.cell && html`<${Note} group=${group} at=${at} />`}
        </button>`;
      })}
    </div>
  </div>`;
}

/** Qué significa cada color, con cuántos hubo. Solo los que aparecen. */
export function Legend({ records }) {
  const totals = {};
  for (const record of records) totals[outcome(record)] = (totals[outcome(record)] || 0) + 1;
  const names = {
    ok: n => t(`${count(n)} ${n === 1 ? 'llegó' : 'llegaron'}`, `${count(n)} arrived`),
    live: n => t(`${count(n)} en camino`, `${count(n)} on the way`),
    store: n => t(`${count(n)} ${n === 1 ? 'descarga' : 'descargas'} de almacenes`, `${count(n)} library ${n === 1 ? 'download' : 'downloads'}`),
    bad: n => t(`${count(n)} no ${n === 1 ? 'llegó' : 'llegaron'}`, `${count(n)} didn't arrive`),
  };
  return html`<ul class="legend">${Object.keys(names).filter(k => totals[k]).map(k => html`<li><i class=${`dot ${k}`} />${names[k](totals[k])}</li>`)}</ul>`;
}
