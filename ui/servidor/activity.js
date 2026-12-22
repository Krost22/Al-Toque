// La actividad: quién envió qué, a quién, cuándo y cuánto pesó. El contenido nunca pasa por aquí.

import { cls, html, t, useEffect, useRef, useState } from '/comun/core.js';
import { Avatar } from '/comun/avatars.js';
import { reason } from '/comun/errors.js';
import { bytes, capital, clock, dayName, duration, files, fullDate, some, speed } from '/comun/format.js';
import { Icon } from '/comun/icons.js';
import { FAMILIES, kindName } from '/comun/kinds.js';
import { Button, attempt, confirm, fail, openMenu } from '/comun/widgets.js';
import { get, go, remove } from './api.js';
import { envios, outcome } from './quipu.js';
import { activityVersion, members, nameOf, person } from './state.js';

const PAGE = 100;

const resultText = r =>
  ({
    ok: r.store ? t('Descargado', 'Downloaded') : t('Llegó', 'Arrived'),
    partial: t('Llegó en parte', 'Partly arrived'),
    declined: t('No lo aceptaron', 'Declined'),
    cancelled: r.stopped ? t('Lo detuviste', 'You stopped it') : t('Cancelado', 'Cancelled'),
    failed: t('No llegó', "Didn't arrive"),
    lost: t('No se supo cómo terminó', "Its outcome isn't known"),
  })[r.result] || r.result;

function Details({ record }) {
  const seconds = record.ended ? (new Date(record.ended) - new Date(record.started)) / 1000 : 0;
  const hidden = record.files - record.names.length;
  return html`<div class="record-more">
    <p class="soft num">${fullDate(record.started)}${seconds >= 1 ? t(`, tardó ${duration(seconds)}`, `, took ${duration(seconds)}`) : ''}${seconds >= 1 && record.transferred > 1e6 ? ` (${speed(record.transferred / seconds)})` : ''}</p>
    ${record.error && html`<p>${capital(reason(record.error))}.</p>`}
    ${record.result !== 'ok' && record.transferred < record.bytes && html`<p class="soft">${bytes(record.transferred)} ${t('de', 'of')} ${bytes(record.bytes)}</p>`}
    <ul>${record.names.map(name => html`<li>${name}</li>`)}${hidden > 0 && html`<li class="soft">${t(`y ${hidden} más`, `and ${hidden} more`)}</li>`}</ul>
    ${!record.store && record.toldBy?.length === 1 && html`<p class="soft">${t('Lo contó solo uno de los dos equipos.', 'Only one of the two devices reported it.')}</p>`}
  </div>`;
}

function Record({ hub, record }) {
  const [open, setOpen] = useState(false), from = person(hub, record.from), to = person(hub, record.to), state = outcome(record);
  return html`<li class=${cls('record', open && 'open')}>
    <button type="button" aria-expanded=${open} onClick=${() => setOpen(!open)}>
      <time class="num soft">${clock(record.started)}</time>
      <span class="pair">${record.store ? html`<span class="kind-tile k-folder"><${Icon} name="store" size="18" /></span>` : html`<${Avatar} ...${from} size="34" />`}<i class=${cls('tie', state)} /><${Avatar} ...${to} size="34" /></span>
      <span class="grow"><b class="ellipsis">${from.name} ${t('a', 'to')} ${to.name}</b><span class="soft ellipsis">${some(record.names, 1) || files(record.files)}</span></span>
      <span class="num record-size">${bytes(state === 'ok' || state === 'store' ? record.transferred : record.bytes)}</span>
      <span class=${cls('record-result', state === 'bad' && state)}>${resultText(record)}</span>
    </button>
    ${open && html`<${Details} record=${record} />`}
  </li>`;
}

export function Activity({ hub, device = '' }) {
  const changes = activityVersion.use();
  const [typed, setTyped] = useState(''), [filter, setFilter] = useState({ q: '', kind: '', show: '', days: '' }), [page, setPage] = useState(null);
  const asked = useRef(0), set = change => setFilter(now => ({ ...now, ...change }));
  const params = { ...filter, device };
  const load = async offset => {
    const turn = ++asked.current;
    try {
      const limit = offset ? PAGE : Math.min(500, Math.max(PAGE, page?.items.length ?? 0));
      const next = await get('/api/admin/activity', { ...params, offset, limit });
      if (turn === asked.current) setPage(now => (offset && now ? { ...next, items: [...now.items, ...next.items] } : next));
    } catch (problem) {
      fail(problem);
    }
  };
  useEffect(() => {
    const timer = setTimeout(() => setFilter(now => (now.q === typed.trim() ? now : { ...now, q: typed.trim() })), 200);
    return () => clearTimeout(timer);
  }, [typed]);
  useEffect(() => void load(0), [filter, device, changes]);

  const days = new Map();
  for (const record of page?.items ?? []) {
    const day = capital(dayName(record.started));
    days.set(day, [...(days.get(day) || []), record]);
  }
  const filtered = Object.values(params).some(Boolean);
  const select = (label, value, options, change) => html`<select aria-label=${label} value=${value} onChange=${e => change(e.currentTarget.value)}>
    ${options.map(([key, text]) => html`<option value=${key} selected=${key === value}>${text}</option>`)}</select>`;
  const menu = [
    {
      icon: 'download',
      text: t('Guardar como hoja de cálculo', 'Save as spreadsheet'),
      run: () => (location.href = `/api/admin/activity.csv?${new URLSearchParams(Object.entries(params).filter(([, v]) => v))}`),
    },
    {
      icon: 'trash',
      text: t('Borrar toda la actividad', 'Clear all activity'),
      danger: true,
      run: async () => {
        const sure = await confirm({ title: t('Borrar toda la actividad', 'Clear all activity'), text: t('Se borra el registro de todos los envíos. No se puede deshacer.', "The record of every transfer is deleted. This can't be undone."), action: t('Borrar', 'Clear') });
        if (sure) await attempt(() => remove('/api/admin/activity'));
      },
    },
  ];
  return html`<div class="section-head"><h1 class="grow">${t('Actividad', 'Activity')}</h1>
      <${Button} icon="more" kind="quiet" aria-label=${t('Más acciones', 'More actions')} onClick=${e => void openMenu(e.currentTarget, menu)} /></div>
    <div class="filters">
      <label class="search grow"><${Icon} name="search" /><input type="search" value=${typed} onInput=${e => setTyped(e.currentTarget.value)}
        aria-label=${t('Buscar', 'Search')} placeholder=${t('Persona o archivo', 'Person or file')} /></label>
      ${select(t('Equipo', 'Device'), device, [['', t('Todos los equipos', 'All devices')], ...members(hub).map(d => [d.id, nameOf(d)])], id => go('actividad', id))}
      ${select(t('Tipo de archivo', 'File type'), filter.kind, [['', t('Cualquier archivo', 'Any file')], ...FAMILIES.map(k => [k, kindName(k)])], kind => set({ kind }))}
      ${select(t('Resultado', 'Result'), filter.show, [['', t('Todo', 'Everything')], ['ok', t('Lo que llegó', 'What arrived')], ['failed', t('Lo que no llegó', "What didn't arrive")], ['store', t('Descargas de almacenes', 'Library downloads')]], show => set({ show }))}
      ${select(t('Cuándo', 'When'), filter.days, [['', t('Siempre', 'Any time')], ['1', t('Último día', 'Last day')], ['7', t('Última semana', 'Last week')], ['30', t('Último mes', 'Last month')]], d => set({ days: d }))}
    </div>
    ${page && page.total > 0 && html`<p class="soft num">${envios(page.total)}, ${bytes(page.bytes)}</p>`}
    ${page && !page.total &&
    html`<div class="empty framed">${filtered
      ? html`<p>${t('Ningún envío coincide con esos filtros.', 'No transfers match those filters.')}</p>
          <${Button} onClick=${() => {
            setTyped('');
            setFilter({ q: '', kind: '', show: '', days: '' });
            go('actividad');
          }}>${t('Ver todo', 'Show everything')}<//>`
      : html`<h2>${t('Sin actividad por ahora', 'No activity yet')}</h2><p>${t('Aquí queda cada envío entre los equipos unidos: quién, a quién, qué archivos y cuánto pesaron.', 'Every transfer between joined devices is kept here: who, to whom, which files and how big.')}</p>`}</div>`}
    ${[...days].map(([day, records]) => html`<section class="log-day" key=${day}><h2>${day}</h2><ul>${records.map(r => html`<${Record} key=${r.session} hub=${hub} record=${r} />`)}</ul></section>`)}
    ${page && page.items.length < page.total && html`<${Button} class="more-button" onClick=${() => load(page.items.length)}>${t('Ver más', 'Show more')}<//>`}`;
}
