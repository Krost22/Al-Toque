// Lo mínimo para escribir la interfaz: Preact con plantillas (sin compilar nada), textos en dos idiomas y preferencias.

import { Component, Fragment, createContext, createPortal, h, render } from './lib/preact.js';
import { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from './lib/hooks.js';
import htm from './lib/htm.js';

export const html = htm.bind(h);
export { Component, Fragment, createContext, createPortal, h, render };
export { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState };

// ── Idioma ──────────────────────────────────────────────────────────────────────

let spanish = (navigator.language || 'es').toLowerCase().startsWith('es');

/** El texto en el idioma de la persona: los dos juntos, para que ninguno se quede atrás. */
export const t = (es, en) => (spanish ? es : en);

export const locale = () => (spanish ? 'es' : 'en');

export function setLanguage(language) {
  spanish = (language || navigator.language || 'es').toLowerCase().startsWith('es');
  document.documentElement.lang = locale();
}
setLanguage(null);

// ── Componentes ─────────────────────────────────────────────────────────────────

/**
 * Dibuja la página en un elemento suyo. Directamente en `body` no: Preact se apropiaría de lo que otros módulos hayan puesto ahí,
 * como el sitio de las hojas.
 */
export function mount(tree) {
  const root = document.createElement('div');
  document.body.prepend(root);
  render(tree, root);
}

const same = (a, b) => {
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every(k => Object.is(a[k], b[k]));
};

/** Un componente que no se vuelve a dibujar si recibe lo mismo. */
export function memo(inner) {
  return class extends Component {
    shouldComponentUpdate(next) {
      return !same(this.props, next);
    }
    render(props) {
      return h(inner, props);
    }
  };
}

/** Un valor compartido: `use()` dentro de un componente, `get()` y `set()` en cualquier parte. */
export function shared(value) {
  const listeners = new Set();
  return {
    get: () => value,
    set(next) {
      const resolved = typeof next === 'function' ? next(value) : next;
      if (Object.is(resolved, value)) return;
      value = resolved;
      for (const listener of [...listeners]) listener();
    },
    use() {
      const [, redraw] = useState(0), drawn = value;
      useLayoutEffect(() => {
        const listener = () => redraw(n => n + 1);
        listeners.add(listener);
        // Pudo cambiar entre que se dibujó y ahora.
        if (!Object.is(drawn, value)) listener();
        return () => listeners.delete(listener);
      }, []);
      return value;
    },
  };
}

/** Vuelve a dibujar cada tanto, para textos como «hace 5 min». */
export function useTick(ms) {
  const [, redraw] = useState(0);
  useEffect(() => {
    if (!ms) return undefined;
    const timer = setInterval(() => document.hidden || redraw(n => n + 1), ms);
    return () => clearInterval(timer);
  }, [ms]);
}

export function useEvent(target, name, handler, options) {
  const latest = useRef(handler);
  latest.current = handler;
  useEffect(() => {
    const listener = event => latest.current(event);
    target.addEventListener(name, listener, options);
    return () => target.removeEventListener(name, listener, options);
  }, [target, name]);
}

export const cls = (...names) => names.filter(Boolean).join(' ');

// ── Movimiento ──────────────────────────────────────────────────────────────────

const calm = matchMedia('(prefers-reduced-motion: reduce)');
let forced = null;

/** ¿La persona prefiere menos movimiento? Lo dicen los ajustes de la app o, si no, el sistema. */
export const reduced = () => forced ?? calm.matches;

/** Lo que tarda una ventana en darse por olvidada. */
export const QUIET = 10_000;
/** Lo que dice que alguien la está usando. */
export const SIGNS = ['pointermove', 'pointerdown', 'wheel', 'keydown', 'focus'];

let used = performance.now();
for (const sign of SIGNS) addEventListener(sign, () => (used = performance.now()), { passive: true });

/** Cuánto hace que nadie la toca. */
export const unused = () => performance.now() - used;

/** Si alguien parece estar mirando. Los adornos esperan a eso. */
export const isWatched = () => !document.hidden && !reduced() && unused() < QUIET;

/** `true` o `false` mandan sobre el sistema; `null` lo deja decidir. */
export function setReduced(value) {
  forced = value;
  document.documentElement.classList.toggle('calm', reduced());
}
calm.addEventListener?.('change', () => setReduced(forced));
setReduced(null);
