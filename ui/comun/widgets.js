// Las piezas que se repiten: botones, interruptores, hojas, menús y avisos.

import { Component, cls, createPortal, html, render, shared, t, useEffect, useLayoutEffect, useRef, useState } from './core.js';
import { Icon } from './icons.js';

/** `kind`: primary, quiet o danger. Si `onClick` devuelve una promesa, el botón espera a que termine. */
export function Button({ icon, kind, size, busy, disabled, onClick, class: extra, children, type = 'button', ...rest }) {
  const [working, setWorking] = useState(false), alive = useRef(true);
  useEffect(() => () => void (alive.current = false), []);
  const click = async event => {
    const result = onClick?.(event);
    if (typeof result?.then !== 'function') return;
    setWorking(true);
    try {
      await result;
    } finally {
      if (alive.current) setWorking(false);
    }
  };
  const waits = busy || working;
  return html`<button type=${type} class=${cls('btn', kind, size, !children && 'only-icon', extra)} onClick=${click} disabled=${waits || disabled}
    aria-busy=${waits || undefined} ...${rest}>
    ${waits ? html`<span class="spinner" />` : icon && html`<${Icon} name=${icon} size=${size === 'small' ? 16 : 18} />`}${children}
  </button>`;
}

export function Switch({ checked, onChange, label, hint, disabled }) {
  return html`<label class=${cls('switch-row', disabled && 'disabled')}>
    <span class="grow"><span class="switch-label">${label}</span>${hint && html`<span class="hint">${hint}</span>`}</span>
    <input type="checkbox" class="switch" role="switch" checked=${checked} disabled=${disabled} onChange=${e => onChange(e.currentTarget.checked)} />
  </label>`;
}

export function Field({ label, hint, error, children }) {
  return html`<label class="field">
    <span class="field-label">${label}</span>
    ${children}
    ${error ? html`<span class="field-error" role="alert">${error}</span>` : hint && html`<span class="hint">${hint}</span>`}
  </label>`;
}

export function Check({ checked, onChange, label }) {
  return html`<input type="checkbox" class="check" aria-label=${label} checked=${checked} onClick=${e => e.stopPropagation()}
    onChange=${e => onChange(e.currentTarget.checked, e)} />`;
}

/** Elegir una de pocas opciones, todas a la vista. */
export function Choice({ options, value, onChange, label }) {
  return html`<div class="choice" role="radiogroup" aria-label=${label}>
    ${options.map(
      ([key, text, icon]) => html`<button type="button" key=${key} role="radio" aria-checked=${key === value} title=${icon ? text : undefined}
        aria-label=${icon ? text : undefined} onClick=${() => onChange(key)}>${icon ? html`<${Icon} name=${icon} size="17" />` : text}</button>`,
    )}
  </div>`;
}

// ── Hojas ───────────────────────────────────────────────────────────────────────

/** Una hoja sobre lo demás. Se cierra con Esc, con la X o tocando fuera. */
export function Sheet({ title, onClose, children, wide, class: extra }) {
  const dialog = useRef(), pressed = useRef(false);
  useLayoutEffect(() => {
    const element = dialog.current;
    element.showModal();
    // El navegador enfoca lo primero que encuentra (la X): mejor lo que haya que rellenar.
    element.querySelector('[data-focus]')?.focus();
    return () => element.close();
  }, []);
  return html`<dialog ref=${dialog} class=${cls('sheet', wide && 'wide', extra)} aria-label=${title}
    onCancel=${e => {
      e.preventDefault();
      if (e.target === dialog.current) onClose();
    }}
    onPointerDown=${e => (pressed.current = e.target === dialog.current)}
    onClick=${e => pressed.current && e.target === dialog.current && onClose()}>
    <div class="sheet-body">
      ${title && html`<header class="sheet-head"><h2>${title}</h2>
        <${Button} icon="close" kind="quiet" aria-label=${t('Cerrar', 'Close')} onClick=${() => void onClose()} /></header>`}
      ${children}
    </div>
  </dialog>`;
}

const layer = document.createElement('div');
document.body.append(layer);

/** Muestra una hoja desde cualquier parte y espera la respuesta. */
export function ask(draw) {
  return new Promise(resolve => {
    const host = document.createElement('div');
    layer.append(host);
    const close = answer => {
      render(null, host);
      host.remove();
      resolve(answer);
    };
    render(draw(close), host);
  });
}

/** Pregunta antes de algo que no tiene vuelta atrás. */
export const confirm = ({ title, text, action, danger = true }) =>
  ask(
    close => html`<${Sheet} title=${title} onClose=${() => close(false)}>
      ${text && html`<p>${text}</p>`}
      <footer class="sheet-actions">
        <${Button} onClick=${() => void close(false)}>${t('Cancelar', 'Cancel')}<//>
        <${Button} kind=${danger ? 'danger' : 'primary'} data-focus onClick=${() => void close(true)}>${action}<//>
      </footer>
    <//>`,
  );

/** Pide un texto corto, como el nombre de una carpeta. `save` puede fallar: el motivo se muestra y se puede corregir. */
export const prompt = ({ title, label, value = '', action, save, placeholder, select = value.length }) =>
  ask(close => html`<${PromptSheet} ...${{ title, label, value, action, save, placeholder, select, close }} />`);

function PromptSheet({ title, label, value, action, save, placeholder, select, close }) {
  const [text, setText] = useState(value), [error, setError] = useState(''), [busy, setBusy] = useState(false), input = useRef();
  useLayoutEffect(() => input.current.setSelectionRange(0, select), []);
  const submit = async event => {
    event.preventDefault();
    if (!text.trim()) return;
    setBusy(true);
    try {
      await save(text.trim());
      close(text.trim());
    } catch (problem) {
      setError(problem.message);
      setBusy(false);
    }
  };
  return html`<${Sheet} title=${title} onClose=${() => close(null)}>
    <form onSubmit=${submit}>
      <${Field} label=${label} error=${error}><input ref=${input} data-focus value=${text} placeholder=${placeholder} maxlength="200"
        onInput=${e => setText(e.currentTarget.value)} /><//>
      <footer class="sheet-actions">
        <${Button} onClick=${() => void close(null)}>${t('Cancelar', 'Cancel')}<//>
        <${Button} kind="primary" type="submit" busy=${busy} disabled=${!text.trim()}>${action}<//>
      </footer>
    </form>
  <//>`;
}

// ── Menú ────────────────────────────────────────────────────────────────────────

const menu = shared(null);

/**
 * `items`: [{ icon, text, hint, run, danger, checked, disabled }]. Se abre junto a `anchor`, o donde se hizo clic derecho. Con
 * `checked` (true o false) es una opción entre varias.
 */
export function openMenu(anchor, items) {
  items = items.filter(Boolean);
  if (!items.length) return;
  const box = anchor instanceof Event ? { left: anchor.clientX, right: anchor.clientX, top: anchor.clientY, bottom: anchor.clientY } : anchor.getBoundingClientRect();
  menu.set({ box, items, back: document.activeElement });
}

function closeMenu() {
  const open = menu.get();
  menu.set(null);
  open?.back?.focus?.();
}

export function MenuHost() {
  const open = menu.use(), list = useRef();
  useLayoutEffect(() => {
    if (!open) return;
    const { style, offsetWidth, offsetHeight } = list.current, [over, under] = window.appTheme.edges;
    const left = open.box.right - offsetWidth < 8 ? open.box.left : open.box.right - offsetWidth;
    const below = open.box.bottom + 6 + offsetHeight <= innerHeight - 8 - under;
    style.left = `${Math.max(8, Math.min(left, innerWidth - offsetWidth - 8))}px`;
    style.top = `${Math.max(8 + over, below ? open.box.bottom + 6 : open.box.top - offsetHeight - 6)}px`;
    (list.current.querySelector('[aria-checked=true]') || list.current.querySelector('button')).focus();
  }, [open]);
  if (!open) return null;
  const move = event => {
    const buttons = [...list.current.querySelectorAll('button:enabled')], at = buttons.indexOf(document.activeElement);
    const next = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: buttons.length - 1 }[event.key];
    if (next !== undefined) {
      event.preventDefault();
      buttons[(next + buttons.length) % buttons.length].focus();
    } else if (event.key === 'Escape' || event.key === 'Tab') {
      event.preventDefault();
      event.stopPropagation();
      closeMenu();
    }
  };
  // Encima de todo, también de una hoja abierta.
  const host = [...document.querySelectorAll('dialog[open]')].pop() || document.body;
  return createPortal(
    html`<div class="menu-back" onPointerDown=${closeMenu} onContextMenu=${e => (e.preventDefault(), closeMenu())}>
      <div class="menu" role="menu" ref=${list} onKeyDown=${move} onPointerDown=${e => e.stopPropagation()}>
        ${open.items.map(
          ({ icon, text, hint, run, danger, checked, disabled }) => html`<button type="button" role=${checked === undefined ? 'menuitem' : 'menuitemradio'}
            aria-checked=${checked} class=${cls(danger && 'danger', hint && 'two-lines')} disabled=${disabled} onClick=${() => {
              closeMenu();
              run();
            }}>${icon && html`<${Icon} name=${icon} size="17" />`}
            <span class="grow">${text}${hint && html`<span class="hint">${hint}</span>`}</span>
            ${checked && html`<${Icon} name="check" size="17" />`}</button>`,
        )}
      </div>
    </div>`,
    host,
  );
}

// ── Avisos ──────────────────────────────────────────────────────────────────────

const toasts = shared([]);
let lastToast = 0;

/** Un aviso breve abajo. `action` es [texto, función], por ejemplo para deshacer. */
export function toast(text, { kind = 'info', action, ms = action ? 8000 : 4500 } = {}) {
  const id = ++lastToast, close = () => toasts.set(list => list.filter(one => one.id !== id));
  // El mismo aviso dos veces seguidas es uno solo.
  toasts.set(list => [...list.filter(one => one.text !== text).slice(-2), { id, text, kind, action, close }]);
  setTimeout(close, ms);
  return close;
}

export const fail = problem => void toast(problem?.message || String(problem), { kind: 'error', ms: 7000 });

/** Hace algo y, si falla, lo dice. */
export async function attempt(work, done) {
  try {
    const result = await work();
    if (done) toast(done);
    return result ?? true;
  } catch (problem) {
    fail(problem);
    return null;
  }
}

export function Toasts() {
  const list = toasts.use();
  return html`<div class="toasts" role="status" aria-live="polite">
    ${list.map(
      ({ id, text, kind, action, close }) => html`<div key=${id} class=${cls('toast', kind)}>
        ${kind === 'error' && html`<${Icon} name="alert" />`}<span>${text}</span>
        ${action && html`<button type="button" onClick=${() => {
          close();
          action[1]();
        }}>${action[0]}</button>`}
      </div>`,
    )}
  </div>`;
}

// ── Otros ───────────────────────────────────────────────────────────────────────

/** Una carpeta. Si no cabe se ve el final, que es lo que distingue una de otra. */
export const Path = ({ path }) => html`<span class="path" title=${path}><bdi dir="ltr">${path}</bdi></span>`;

/** Copia un texto. El portapapeles moderno solo existe en páginas seguras; si no, se usa el camino clásico. */
export async function copyText(text, done = t('Copiado', 'Copied')) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const area = document.createElement('textarea');
    area.value = text;
    (document.querySelector('dialog[open]') || document.body).append(area);
    area.select();
    document.execCommand('copy');
    area.remove();
  }
  toast(done);
}

/** Si una parte falla al dibujarse, no se lleva todo por delante. */
export class Safe extends Component {
  componentDidCatch(problem) {
    console.error(problem);
    // Suele ser un instante a medias, cuando ya llegó un dato y falta otro: se vuelve a intentar una vez antes de decirlo.
    const again = Date.now() - (this.last ?? 0) > 10_000;
    this.last = Date.now();
    this.setState({ problem, again });
    if (again) setTimeout(() => this.setState({ problem: null }), 300);
  }
  render({ children }, { problem, again }) {
    if (!problem) return children;
    if (again) return null;
    return html`<div class="empty"><p>${t('Algo falló al mostrar esto.', 'Something failed while showing this.')}</p>
      <${Button} onClick=${() => location.reload()}>${t('Volver a cargar', 'Reload')}<//></div>`;
  }
}
