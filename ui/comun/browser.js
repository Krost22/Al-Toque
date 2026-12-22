// Un almacén por dentro: buscar, filtrar por tipo, ordenar, ver, elegir varios y descargar. Es lo mismo en la app, en la página
// que se abre desde el navegador y en el panel; quien administra recibe además `edit`, con lo que puede cambiar.

import { cls, html, shared, t, useEffect, useRef, useState } from './core.js';
import { ago, bytes, count, files, fullDate } from './format.js';
import { Icon } from './icons.js';
import { FAMILIES, kindIcon, kindName } from './kinds.js';
import { Viewer } from './viewer.js';
import { Button, Check, openMenu } from './widgets.js';

const PAGE = 120;
const NEW_MS = 3 * 86_400_000;

function remembered(key, fallback) {
  try {
    return JSON.parse(localStorage.getItem(key)) ?? fallback;
  } catch {
    return fallback;
  }
}

const view = shared(remembered('almacen-vista', { grid: false, sort: 'name', desc: false }));

function setView(change) {
  view.set(now => ({ ...now, ...change }));
  try {
    localStorage.setItem('almacen-vista', JSON.stringify(view.get()));
  } catch {}
}

const sorts = () => [
  ['name', t('Nombre', 'Name'), false],
  ['date', t('Fecha', 'Date'), true],
  ['size', t('Tamaño', 'Size'), true],
  ['kind', t('Tipo', 'Type'), false],
];

export const isNew = when => Date.now() - new Date(when) < NEW_MS;
const parent = path => (path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : '');

/** El nombre se recorta por el medio: la extensión siempre se ve. */
function Name({ item }) {
  const dot = item.dir ? -1 : item.name.lastIndexOf('.'), cut = dot > 0 && item.name.length - dot <= 8 ? dot : item.name.length;
  return html`<span class="item-name" title=${item.name}><span>${item.name.slice(0, cut)}</span>${item.name.slice(cut)}</span>`;
}

function Picture({ item, url, large }) {
  const [broken, setBroken] = useState(false);
  if (item.thumb && !broken) return html`<img class="item-thumb" src=${url} alt="" loading="lazy" decoding="async" onError=${() => setBroken(true)} />`;
  return html`<span class=${cls('kind-tile', item.dir ? 'k-folder' : `k-${item.kind}`)}>
    <${Icon} name=${item.dir ? 'folder' : kindIcon(item.kind)} size=${large ? 40 : 20} stroke=${large ? 1.4 : 1.75} /></span>`;
}

/** Los filtros: primero todo, luego cada familia que haya, con cuántos. */
function Kinds({ kinds, value, onChange }) {
  const present = FAMILIES.filter(k => kinds[k] || k === value);
  if (present.length < 2 && !value) return null;
  const all = Object.values(kinds).reduce((a, b) => a + b, 0);
  const chip = (key, text, amount) => html`<button type="button" key=${key} class=${cls('chip', key && `k-${key}`)} aria-pressed=${key === value}
    onClick=${() => onChange(key === value ? '' : key)}>
    ${key && html`<${Icon} name=${kindIcon(key)} size="16" />`}${text}<span class="num">${count(amount || 0)}</span></button>`;
  return html`<div class="chips" role="group" aria-label=${t('Tipo de archivo', 'File type')}>
    ${chip('', t('Todo', 'All'), all)}${present.map(k => chip(k, kindName(k), kinds[k]))}
  </div>`;
}

function Crumbs({ store, path, onPath, onDropTo }) {
  const [over, setOver] = useState(null);
  const parts = path.split('/'), last = parts.length - 1;
  const drop = to =>
    onDropTo && {
      onDragOver: e => dragged && (e.preventDefault(), e.stopPropagation(), setOver(to)),
      onDragLeave: () => setOver(null),
      onDrop: e => dragged && (e.preventDefault(), e.stopPropagation(), setOver(null), onDropTo(to)),
    };
  return html`<nav class="crumbs" aria-label=${t('Carpeta', 'Folder')}>
    <button type="button" class=${cls(over === '' && 'over')} onClick=${() => onPath('')} ...${drop('')}>${store.name}</button>
    ${parts.map((part, i) => {
      const to = parts.slice(0, i + 1).join('/');
      return html`<${Icon} name="chevronRight" size="14" />${i === last
        ? html`<b aria-current="page">${part}</b>`
        : html`<button type="button" class=${cls(over === to && 'over')} onClick=${() => onPath(to)} ...${drop(to)}>${part}</button>`}`;
    })}
  </nav>`;
}

/** Lo que se está arrastrando dentro de la página (para mover a una carpeta). */
let dragged = null;

/** `untitled`: el nombre y el botón de volver ya están en otra parte. */
export function Browser({ source, store, path = '', onPath, edit, version = 0, onBack, tools, untitled }) {
  const { grid, sort, desc } = view.use();
  const [typed, setTyped] = useState(''), [q, setQ] = useState(''), [kind, setKind] = useState('');
  const [page, setPage] = useState(null), [problem, setProblem] = useState(''), [chosen, setChosen] = useState(new Map());
  const [viewing, setViewing] = useState(null), [over, setOver] = useState('');
  const asked = useRef(0), anchor = useRef(-1), sentinel = useRef(), more = useRef(false), wanted = useRef('');
  const items = page?.items ?? [], whole = !!page && items.length >= page.total;

  useEffect(() => {
    const timer = setTimeout(() => setQ(typed.trim()), typed ? 180 : 0);
    return () => clearTimeout(timer);
  }, [typed]);

  const load = async (offset, limit) => {
    const turn = ++asked.current;
    more.current = true;
    try {
      const next = await source.list(store.id, { path, q, kind, sort, desc, offset, limit });
      if (turn !== asked.current) return;
      setProblem('');
      setPage(now => (offset && now ? { ...next, items: [...now.items, ...next.items] } : next));
      // Lo elegido que ya no está (se borró o se movió) deja de contar.
      if (!offset) {
        const there = new Map(next.items.map(item => [item.path, item]));
        setChosen(now => (now.size ? new Map([...now.keys()].filter(p => there.has(p)).map(p => [p, there.get(p)])) : now));
      }
    } catch (error) {
      if (turn !== asked.current) return;
      // La carpeta desapareció mientras se miraba, o el enlace llevaba a un archivo: se sube un nivel, y si era un archivo se abre.
      if (error.code === 'gone' && path) {
        wanted.current ||= path;
        onPath(parent(path));
      } else setProblem(error.message);
    } finally {
      if (turn === asked.current) more.current = false;
    }
  };

  useEffect(() => {
    setChosen(new Map());
    anchor.current = -1;
    load(0, PAGE);
  }, [store.id, path, q, kind, sort, desc]);
  useEffect(() => {
    setTyped('');
    setKind('');
  }, [store.id, path]);
  // Alguien cambió algo: se recarga sin perder el lugar ni lo elegido que siga existiendo.
  useEffect(() => {
    if (version && page) load(0, Math.min(500, Math.max(PAGE, items.length)));
  }, [version]);
  useEffect(() => {
    if (!page || whole) return undefined;
    const watcher = new IntersectionObserver(seen => seen.some(s => s.isIntersecting) && !more.current && load(items.length, PAGE), { rootMargin: '600px' });
    watcher.observe(sentinel.current);
    return () => watcher.disconnect();
  }, [page, whole]);

  const searching = !!(q || kind), bare = !store.files && !searching && !typed && !path;
  const fresh = items.filter(item => isNew(item.added)).length;
  // Si todo es nuevo (un almacén recién creado), marcarlo no ayuda.
  const marksNew = fresh > 0 && fresh <= items.length / 2;
  const pick = (index, on, range) => {
    const from = range && anchor.current >= 0 ? anchor.current : index;
    anchor.current = index;
    setChosen(now => {
      const next = new Map(now);
      for (const item of items.slice(Math.min(from, index), Math.max(from, index) + 1)) {
        if (on) next.set(item.path, item);
        else next.delete(item.path);
      }
      return next;
    });
  };
  const viewable = items.filter(item => !item.dir);
  useEffect(() => {
    if (!page || !wanted.current) return;
    const at = viewable.findIndex(item => item.path === wanted.current);
    wanted.current = '';
    if (at >= 0) setViewing(at);
  }, [page]);
  const open = (item, index, event) => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || (chosen.size && !item.dir)) pick(index, !chosen.has(item.path), event.shiftKey);
    else if (item.dir) onPath(item.path);
    else setViewing(viewable.indexOf(item));
  };
  const download = what => source.download(store, what);
  const actions = (item, index) => {
    const group = chosen.size > 1 && chosen.has(item.path) ? [...chosen.values()] : [item];
    const one = group.length === 1;
    return [
      { icon: 'download', text: t('Descargar', 'Download'), run: () => download(group) },
      !chosen.size && { icon: 'check', text: t('Elegir varios', 'Select several'), run: () => pick(index, true) },
      one && source.link && { icon: 'link', text: t('Copiar enlace', 'Copy link'), run: () => source.link(store, item) },
      edit && one && { icon: 'pencil', text: t('Cambiar nombre', 'Rename'), run: () => edit.rename(store, item) },
      edit && { icon: 'folder', text: t('Mover a…', 'Move to…'), run: () => edit.move(store, group, path) },
      edit && {
        icon: item.pinned ? 'pinOff' : 'pin',
        text: item.pinned ? t('Quitar de arriba', 'Unpin') : t('Fijar arriba', 'Pin to top'),
        run: () => edit.pin(store, group, !item.pinned),
      },
      edit && { icon: 'trash', text: t('Eliminar', 'Delete'), danger: true, run: () => edit.remove(store, group) },
    ];
  };
  const moveTo = async folder => {
    const moving = dragged;
    dragged = null;
    if (moving?.length && !moving.some(item => item.path === folder)) await edit.moveTo(store, moving, folder);
  };
  const keys = event => {
    if (event.target.matches('input:not([type=checkbox]), textarea')) return;
    const picked = [...chosen.values()];
    if (event.key === 'Escape' && picked.length) setChosen(new Map());
    else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a') setChosen(new Map(items.map(i => [i.path, i])));
    else if (event.key === 'Delete' && edit && picked.length) edit.remove(store, picked);
    else if (event.key === 'F2' && edit && picked.length === 1) edit.rename(store, picked[0]);
    else if (event.key === 'Backspace' && path && !picked.length) onPath(parent(path));
    else return;
    event.preventDefault();
  };

  const row = (item, index) => {
    const picked = chosen.has(item.path);
    const dragging = edit && {
      draggable: true,
      onDragStart: e => {
        dragged = picked ? [...chosen.values()] : [item];
        e.dataTransfer.effectAllowed = 'move';
        e.dataTransfer.setData('text/plain', item.name);
      },
      onDragEnd: () => {
        dragged = null;
        setOver('');
      },
    };
    const target = edit && item.dir && {
      onDragOver: e => {
        if (!dragged || dragged.some(d => d.path === item.path)) return;
        e.preventDefault();
        e.stopPropagation();
        setOver(item.path);
      },
      onDragLeave: () => setOver(''),
      onDrop: e => {
        if (!dragged) return;
        e.preventDefault();
        e.stopPropagation();
        setOver('');
        moveTo(item.path);
      },
    };
    return html`<li key=${item.path} class=${cls('item', picked && 'chosen', over === item.path && 'over')} ...${dragging} ...${target}
      onContextMenu=${e => (e.preventDefault(), openMenu(e, actions(item, index)))}>
      <${Check} checked=${picked} label=${t(`Elegir ${item.name}`, `Select ${item.name}`)} onChange=${(on, e) => pick(index, on, e.shiftKey)} />
      <button type="button" class="item-main" onClick=${e => open(item, index, e)}>
        <${Picture} item=${item} url=${item.thumb && source.thumb(store, item)} large=${grid} />
        <span class="item-text">
          <span class="item-line"><${Name} item=${item} />
            ${item.pinned && html`<${Icon} name="pin" size="14" class="item-pin" />`}
            ${marksNew && isNew(item.added) && html`<span class="badge new">${t('Nuevo', 'New')}</span>`}</span>
          ${searching && parent(item.path) !== path && html`<span class="item-where ellipsis">${t('en', 'in')} ${parent(item.path) || store.name}</span>`}
        </span>
        <span class="item-size num">${!item.dir ? bytes(item.size) : item.files ? files(item.files) : t('Vacía', 'Empty')}</span>
        <time class="item-date" title=${fullDate(item.modified)}>${ago(item.modified)}</time>
      </button>
      <span class="item-tools">
        ${!edit && html`<${Button} icon="download" kind="quiet" size="small" aria-label=${t(`Descargar ${item.name}`, `Download ${item.name}`)}
          onClick=${() => download([item])} />`}
        ${(edit || source.link) && html`<${Button} icon="more" kind="quiet" size="small" aria-label=${t('Más acciones', 'More actions')}
          onClick=${e => void openMenu(e.currentTarget, actions(item, index))} />`}
      </span>
    </li>`;
  };

  const picked = [...chosen.values()], sortName = sorts().find(([key]) => key === sort)[1];
  const total = picked.reduce((sum, item) => sum + item.size, 0);
  return html`<section class="browser" onKeyDown=${keys} tabindex="-1">
    ${untitled ? !path && store.description && html`<p class="soft">${store.description}</p>` : html`<header class=${cls('browser-head', onBack && 'with-back')}>
      ${onBack && html`<${Button} icon="chevronLeft" kind="quiet" aria-label=${t('Volver a los almacenes', 'Back to libraries')} onClick=${() => void onBack()} />`}
      <h1>${store.name}</h1>
      <p class="soft">${store.description || (store.files ? `${files(store.files)}, ${bytes(store.bytes)}` : t('Vacío', 'Empty'))}</p>
      ${tools && html`<div class="browser-actions">${tools}</div>`}
    </header>`}
    ${!bare &&
    html`<div class="browser-tools">
      <label class="search grow"><${Icon} name="search" />
        <input type="search" value=${typed} aria-label=${t('Buscar', 'Search')} onInput=${e => setTyped(e.currentTarget.value)}
          placeholder=${t(`Buscar en ${path ? path.split('/').pop() : store.name}`, `Search ${path ? path.split('/').pop() : store.name}`)} />
      </label>
      <${Button} icon="sort" class="sort" aria-label=${t(`Ordenar: ${sortName}`, `Sort: ${sortName}`)} onClick=${e =>
        void openMenu(e.currentTarget, sorts().map(([key, text, down]) => ({
          icon: key === sort ? (desc ? 'arrowDown' : 'arrowUp') : 'blank',
          text,
          run: () => setView(key === sort ? { desc: !desc } : { sort: key, desc: down }),
        })))}><span class="wide-only">${sortName}</span><//>
      <${Button} icon=${grid ? 'list' : 'grid'} aria-label=${grid ? t('Ver como lista', 'View as list') : t('Ver en cuadrícula', 'View as grid')}
        onClick=${() => void setView({ grid: !grid })} />
    </div>`}
    ${page && html`<${Kinds} kinds=${page.kinds} value=${kind} onChange=${setKind} />`}
    ${path && html`<${Crumbs} store=${store} path=${path} onPath=${onPath} onDropTo=${edit && moveTo} />`}
    ${problem
      ? html`<div class="empty"><p>${problem}</p><${Button} icon="retry" onClick=${() => load(0, PAGE)}>${t('Reintentar', 'Try again')}<//></div>`
      : page && !items.length
        ? html`<div class="empty">
            ${searching
              ? html`<p>${t('Nada coincide con lo que buscas.', 'Nothing matches your search.')}</p>
                  <${Button} onClick=${() => void (setTyped(''), setKind(''))}>${t('Ver todo', 'Show everything')}<//>`
              : edit?.empty?.(store, path) || html`<p>${t('Aquí todavía no hay nada.', "There's nothing here yet.")}</p>`}
          </div>`
        : html`<ul class=${cls('items', grid && 'grid', chosen.size && 'choosing')}>${items.map(row)}</ul>
            <div ref=${sentinel} class="more">${page && !whole && html`<span class="spinner" />`}</div>`}
    ${picked.length > 0 &&
    html`<div class="chosen-bar" role="toolbar">
      <${Button} icon="close" kind="quiet" size="small" aria-label=${t('No elegir nada', 'Clear selection')} onClick=${() => void setChosen(new Map())} />
      <b class="grow num">${picked.length === 1 ? t('1 elegido', '1 selected') : t(`${count(picked.length)} elegidos`, `${count(picked.length)} selected`)}
        <span class="soft"> ${bytes(total)}</span></b>
      ${edit && html`<${Button} icon="trash" kind="quiet" aria-label=${t('Eliminar', 'Delete')} onClick=${() => edit.remove(store, picked)} />
        <${Button} icon="folder" class="wide-only" onClick=${() => edit.move(store, picked, path)}>${t('Mover', 'Move')}<//>`}
      <${Button} kind="primary" icon="download" onClick=${() => download(picked)}>${t('Descargar', 'Download')}<//>
    </div>`}
    ${viewing !== null &&
    html`<${Viewer} items=${viewable} start=${viewing} urlOf=${item => source.raw(store, item)} onDownload=${item => download([item])}
      onClose=${() => setViewing(null)} />`}
  </section>`;
}

// ── La lista de almacenes ───────────────────────────────────────────────────────

/** Qué hay dentro, de un vistazo: una franja con la proporción de cada familia. */
export function Mix({ kinds }) {
  const present = FAMILIES.filter(k => kinds[k]);
  if (!present.length) return html`<span class="mix" />`;
  return html`<span class="mix" role="img" aria-label=${present.map(k => `${kindName(k)}: ${kinds[k]}`).join(', ')}>
    ${present.map(k => html`<i class=${`k-${k}`} style=${{ flexGrow: kinds[k] }} />`)}</span>`;
}

export function StoreTile({ store, onOpen, children, class: extra, ...rest }) {
  return html`<li class=${cls('store', store.missing && 'missing', extra)} ...${rest}>
    <button type="button" class="store-main" onClick=${onOpen}>
      <span class="store-name">${store.name}${store.membersOnly && html`<${Icon} name="lock" size="14" />`}</span>
      <span class="soft">${store.missing ? t('Falta la carpeta', 'Its folder is missing') : store.files ? `${files(store.files)}, ${bytes(store.bytes)}` : t('Vacío', 'Empty')}</span>
      <${Mix} kinds=${store.kinds} />
    </button>
    ${children}
  </li>`;
}
