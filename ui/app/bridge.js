// El puente con el programa: pedirle cosas y enterarse de lo que cambia.

import { QUIET, SIGNS, setLanguage, setReduced, shared, t, unused } from '/comun/core.js';
import { reason } from '/comun/errors.js';
import { capital } from '/comun/format.js';
import { attempt } from '/comun/widgets.js';
import { core, event, phone } from './host.js';

// Cada tema llega entero cuando algo suyo cambia (ver `state.rs`).
export const me = shared(null);
export const people = shared({ list: [], groups: [] });
export const transfers = shared([]);
export const offers = shared([]);
export const pairing = shared({ addresses: [], prompts: [] });
export const hubs = shared([]);
export const recent = shared([]);
export const pending = shared(null);
export const corner = shared([]);
export const update = shared({ state: '' });

const topics = { me, people, transfers, offers, pairing, hubs, recent, pending, corner, update };

const explain = code =>
  ({
    invalid: t('Ese código o dirección no es válido.', "That code or address isn't valid."),
    self: t('Ese código es el de este equipo.', "That's this device's own code."),
    image: t('Esa imagen no se puede abrir. Prueba con otra, en JPG o PNG.', "That image can't be opened. Try another one, in JPG or PNG."),
    group: t('Escribe un nombre para el grupo. Como máximo hay 30.', 'Type a name for the group. 30 at most.'),
    dangerous: t('Es un programa: confirma antes de abrirlo.', "It's a program: confirm before opening it."),
    update: t('No se pudo descargar la versión nueva. Prueba otra vez en un momento.', "The new version couldn't be downloaded. Try again in a moment."),
  })[code] || `${capital(reason(code))}.`;

/** Le pide algo al programa. Si no se puede, el error ya viene explicado y `code` dice cuál fue. */
export async function call(name, args) {
  try {
    return await core.invoke(name, args);
  } catch (problem) {
    if (!problem?.code) console.error(name, problem);
    throw Object.assign(new Error(explain(problem?.code ?? String(problem))), { code: problem?.code });
  }
}

/** Igual, para lo que no hay que esperar: si falla, sale un aviso. */
export const tell = (name, args) => attempt(() => call(name, args));

/** Escucha un aviso del programa mientras el componente exista. */
export function onEvent(name, handler) {
  const stop = event.listen(name, ({ payload }) => handler(payload));
  return () => void stop.then(end => end());
}

function receive(name, value) {
  if (name === 'me') {
    const { language, animationMode } = value.settings;
    setLanguage(language === 'auto' ? null : language);
    setReduced({ reduced: true, full: false }[animationMode] ?? null);
    document.documentElement.classList.toggle('is-mac', value.platform === 'macos');
  }
  topics[name].set(value);
}

/** Una ventana olvidada le devuelve su memoria al sistema hasta que la vuelvan a usar. */
function restWhenUnused() {
  let resting = false;
  const check = () => {
    const left = QUIET - unused();
    if (left > 0) return setTimeout(check, left);
    resting = true;
    core.invoke('attended', { on: false });
  };
  const wake = () => {
    if (!resting) return;
    resting = false;
    core.invoke('attended', { on: true });
    setTimeout(check, QUIET);
  };
  for (const sign of SIGNS) addEventListener(sign, wake, { passive: true });
  setTimeout(check, QUIET);
}

/** Trae los temas que usa esta página, la dibuja y avisa que ya puede mostrarse la ventana. */
export async function start(names, draw) {
  document.documentElement.classList.toggle('is-phone', phone);
  const fresh = new Set();
  await event.listen('topic', ({ payload: [name, value] }) => {
    fresh.add(name);
    receive(name, value);
  });
  for (const [name, value] of await core.invoke('read', { topics: names })) {
    // Lo que cambió mientras tanto es más nuevo que esta foto.
    if (!fresh.has(name)) receive(name, value);
  }
  draw();
  await document.fonts.ready;
  setTimeout(() => core.invoke('ready'), 30);
  if (!phone) restWhenUnused();
}

/** Mover la ventana desde su cabecera. */
export function dragWindow(press, onDouble) {
  if (phone || press.button || press.target.closest('button, input, textarea, a')) return;
  if (press.detail === 2) onDouble?.();
  else core.invoke('plugin:window|start_dragging');
}
