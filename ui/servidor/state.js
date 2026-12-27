// Lo que el panel sabe del servidor, y cómo se mantiene al día con sus avisos.

import { shared } from '/comun/core.js';
import { fail } from '/comun/widgets.js';
import { get, listen } from './api.js';
import { whenIdle } from './uploads.js';

/** Todo menos la actividad: equipos, almacenes, ajustes, reglas. */
export const overview = shared(null);
/** Lo de hoy y lo que se está enviando ahora. */
export const today = shared(null);
/** Sube cada vez que cambia el contenido de un almacén. */
export const versions = shared({});
/** Sube con cada cambio en la actividad. */
export const activityVersion = shared(0);
export const lost = shared(false);

/** Junta varios pedidos seguidos en uno; si llega otro mientras tanto, repite al terminar. */
function gathered(work, ms) {
  let timer = 0, running = false, again = false;
  const run = async () => {
    timer = 0;
    if (running) {
      again = true;
      return;
    }
    running = true;
    try {
      await work();
    } catch (problem) {
      if (!['login', 'offline'].includes(problem.code)) fail(problem);
    }
    running = false;
    if (again) {
      again = false;
      later();
    }
  };
  const later = () => void (timer ||= setTimeout(run, ms));
  return later;
}

const midnight = () => new Date(new Date().setHours(0, 0, 0, 0)).toISOString();

async function loadOverview() {
  const next = await get('/api/admin/overview'), before = overview.get();
  // El servidor se actualizó: esta página es de la versión anterior.
  if (before && before.version !== next.version) whenIdle(() => location.reload());
  overview.set(next);
}

async function loadToday() {
  const [{ live }, done] = await Promise.all([get('/api/admin/live'), get('/api/admin/activity', { since: midnight(), limit: 500 })]);
  today.set({ live, ...done });
}

export const refresh = gathered(loadOverview, 60);
const refreshToday = gathered(loadToday, 250);

export async function start() {
  await Promise.all([loadOverview(), loadToday()]);
  const everything = () => {
    refresh();
    refreshToday();
    activityVersion.set(n => n + 1);
    versions.set(now => Object.fromEntries((overview.get()?.stores ?? []).map(s => [s.id, (now[s.id] || 0) + 1])));
  };
  return listen(
    '/api/admin/events',
    event => {
      if (event.topic === 'activity') {
        refreshToday();
        activityVersion.set(n => n + 1);
        return;
      }
      if (event.topic === 'store') versions.set(now => ({ ...now, [event.id]: (now[event.id] || 0) + 1 }));
      refresh();
    },
    everything,
    lost.set,
  );
}

// ── Personas ────────────────────────────────────────────────────────────────────

export const nameOf = device => device.label || device.name;
export const members = hub => hub.devices.filter(d => !d.pending);
export const waiting = hub => hub.devices.filter(d => d.pending);

/** Cómo se muestra a quien participa en un envío, aunque ya no esté unido. */
export function person(hub, party) {
  const device = party.id && hub.devices.find(d => d.id === party.id);
  return device ? { id: device.avatar, color: device.color, name: nameOf(device) } : { id: null, name: party.name || '?' };
}
