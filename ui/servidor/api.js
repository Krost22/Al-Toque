// Hablar con el servidor. Cada problema llega con un código; aquí se convierte en una frase que dice qué hacer.

import { t } from '/comun/core.js';
import { duration } from '/comun/format.js';

const explain = (code, detail) =>
  ({
    offline: t('El servidor no responde. Comprueba que siga encendido y en esta red.', "The server isn't answering. Check that it's on and on this network."),
    gone: t('Eso ya no está en el servidor.', "That's no longer on the server."),
    exists: t('Ya hay algo con ese nombre.', 'Something with that name already exists.'),
    login: t('Tu sesión terminó. Entra de nuevo.', 'Your session ended. Sign in again.'),
    forbidden: t('El servidor no aceptó el cambio. Vuelve a cargar la página.', "The server didn't accept the change. Reload the page."),
    host: t('Entra con la dirección que muestra el servidor en Ajustes.', 'Use the address shown in the server settings.'),
    browserOff: t('Este servidor solo se puede ver desde la app de Al Toque.', 'This server can only be opened from the Al Toque app.'),
    insecure: t('Para administrar desde otro equipo, entra con https://', 'To manage it from another computer, use https://'),
    password: t('Esa no es la contraseña.', "That's not the password."),
    code: t('Ese no es el código que muestra el servidor.', "That's not the code shown by the server."),
    wait: t(`Demasiados intentos. Espera ${duration(+detail || 30)} y prueba otra vez.`, `Too many attempts. Wait ${duration(+detail || 30)} and try again.`),
    configured: t('Alguien ya configuró este servidor. Entra con su contraseña.', 'Someone already set up this server. Sign in with its password.'),
    setup: t('Este servidor todavía no está configurado. Vuelve a cargar la página.', "This server isn't set up yet. Reload the page."),
    shortPassword: t(`La contraseña necesita al menos ${detail} caracteres.`, `The password needs at least ${detail} characters.`),
    name: t('Ese nombre no sirve. Prueba con otro, sin símbolos especiales.', "That name won't work. Try another one without unusual symbols."),
    kind: t(`Este almacén no acepta «${detail}».`, `This library doesn't accept “${detail}”.`),
    folder: t('Esa carpeta no existe en el servidor.', "That folder doesn't exist on the server."),
    folderUnsafe: t('Esa carpeta es del sistema o de Al Toque. Elige otra.', 'That folder belongs to the system or to Al Toque. Choose another one.'),
    denied: t('El servidor no tiene permiso para usar esa carpeta.', "The server isn't allowed to use that folder."),
    inside: t('Una carpeta no cabe dentro de sí misma.', "A folder can't go inside itself."),
    interrupted: t('La subida se cortó. Prueba otra vez.', 'The upload was interrupted. Try again.'),
    unreadable: t('Ese archivo cambió o ya no está donde estaba. Elígelo otra vez.', 'That file changed or is no longer where it was. Choose it again.'),
    diskFull: t('El disco del servidor está lleno.', "The server's disk is full."),
    tooMany: t('El servidor está muy ocupado. Prueba en un momento.', 'The server is very busy. Try again in a moment.'),
  })[code] || t(`El servidor no pudo hacerlo (${code}).`, `The server couldn't do it (${code}).`);

export class Problem extends Error {
  constructor(code, detail) {
    super(explain(code, detail));
    this.code = code;
    this.detail = detail;
  }
}

let onSignedOut = () => {};
export const whenSignedOut = handler => (onSignedOut = handler);

/** El problema que cuenta una respuesta que no salió bien. */
export function problemOf(status, text) {
  let told = {};
  try {
    told = JSON.parse(text);
  } catch {}
  if (told.error === 'login') onSignedOut();
  return new Problem(told.error || String(status), told.detail);
}

export async function call(method, path, body) {
  const headers = {}, sent = body === undefined ? undefined : JSON.stringify(body);
  if (method !== 'GET') headers['x-altoque'] = '1';
  if (sent) headers['content-type'] = 'application/json';
  let response;
  try {
    // Un cambio se termina de mandar aunque se cierre o recargue la página (el navegador lo permite hasta 64 KB).
    response = await fetch(path, { method, headers, body: sent, keepalive: method !== 'GET' && (sent?.length ?? 0) < 15_000 });
  } catch {
    throw new Problem('offline');
  }
  const text = await response.text();
  if (!response.ok) throw problemOf(response.status, text);
  return text ? JSON.parse(text) : null;
}

const query = params => new URLSearchParams(Object.entries(params).filter(([, v]) => v !== '' && v !== undefined && v !== null && v !== false));

export const get = (path, params) => call('GET', params ? `${path}?${query(params)}` : path);
export const post = (path, body = {}) => call('POST', path, body);
export const remove = path => call('DELETE', path);

/**
 * Escucha avisos del servidor. `onBack` se llama cuando vuelve después de un corte. Una pestaña escondida suelta la conexión: el
 * navegador solo permite seis por servidor, y con varias pestañas abiertas las demás se quedarían esperando.
 */
export function listen(path, onEvent, onBack, onLost) {
  let missed = false, source = null, timer = 0;
  const close = () => {
    clearTimeout(timer);
    source?.close();
    source = null;
    missed = true;
  };
  const open = () => {
    clearTimeout(timer);
    source = new EventSource(path);
    source.onmessage = event => onEvent(JSON.parse(event.data));
    source.onopen = () => {
      if (missed) onBack?.();
      missed = false;
      onLost?.(false);
    };
    source.onerror = () => {
      missed = true;
      onLost?.(true);
      // El navegador reintenta solo, salvo que la respuesta no fuera un flujo.
      if (source?.readyState === EventSource.CLOSED) timer = setTimeout(open, 4000);
    };
  };
  const watch = () => {
    clearTimeout(timer);
    if (document.hidden) timer = setTimeout(close, 20_000);
    else if (!source || source.readyState === EventSource.CLOSED) open();
  };
  document.addEventListener('visibilitychange', watch);
  open();
  return () => {
    document.removeEventListener('visibilitychange', watch);
    close();
  };
}

// ── De dónde salen los archivos de un almacén ───────────────────────────────────

const encode = path => path.split('/').map(encodeURIComponent).join('/');
const base = store => `/api/stores/${store.id}`;

function follow(url) {
  const link = document.createElement('a');
  link.href = url;
  link.download = '';
  document.body.append(link);
  link.click();
  link.remove();
}

export const source = {
  list: (id, params) => get(`/api/stores/${id}/items`, params),
  raw: (store, item) => `${base(store)}/raw/${encode(item.path)}`,
  // La fecha en la dirección: si la imagen cambia, se pide otra vez.
  thumb: (store, item) => `${base(store)}/thumb/${encode(item.path)}?v=${Date.parse(item.modified)}-${item.size}`,
  download(store, items) {
    if (items.length === 1 && !items[0].dir) {
      follow(`${source.raw(store, items[0])}?download=true`);
      return;
    }
    // Varios van juntos en un ZIP que se arma sobre la marcha.
    const form = document.createElement('form');
    form.method = 'post';
    form.action = `${base(store)}/zip`;
    const field = document.createElement('input');
    field.type = 'hidden';
    field.name = 'paths';
    field.value = JSON.stringify(items.map(item => item.path));
    form.append(field);
    document.body.append(form);
    form.submit();
    form.remove();
  },
};

// ── Dónde está cada cosa en la página ───────────────────────────────────────────

/** `#/almacenes/abc/Carpeta/Otra` → ['almacenes', 'abc', 'Carpeta/Otra'] */
export function place() {
  const [page = '', id = '', ...path] = location.hash.replace(/^#\/?/, '').split('/');
  const decode = text => {
    try {
      return decodeURIComponent(text);
    } catch {
      return text;
    }
  };
  return [page, id, path.map(decode).join('/')];
}

export const go = (page, id = '', path = '') => {
  location.hash = `#/${page}${id && `/${id}`}${path && `/${encode(path)}`}`;
};
