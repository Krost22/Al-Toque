// Subir archivos a un almacén: arrastrados o elegidos, sueltos o en carpetas, varios a la vez y con el avance a la vista.

import { ask, attempt, Button, Sheet, toast } from '/comun/widgets.js';
import { Cord } from '/comun/cord.js';
import { bytes, files as filesOf } from '/comun/format.js';
import { html, shared, t, useState } from '/comun/core.js';
import { Problem, post, problemOf } from './api.js';

const AT_ONCE = 3;
/** Desde este tamaño se pregunta antes de mandar: el servidor no puede decir que no a mitad de un archivo sin cortar la conexión. */
const ASK_FIRST = 64 * 1024;

/** Lo que se está subiendo: { where, total, bytes, sent, done, failed, skipped, stopped }. */
const batch = shared(null);
let queue = [], active = new Set(), answer = null, asking = null;

// ── Elegir ──────────────────────────────────────────────────────────────────────

/** Abre el selector del sistema. */
export function choose(folder = false) {
  return new Promise(resolve => {
    const input = document.createElement('input');
    input.type = 'file';
    input.multiple = true;
    input.webkitdirectory = folder;
    input.onchange = () => resolve([...input.files].map(file => ({ file, path: file.webkitRelativePath || file.name })));
    input.oncancel = () => resolve([]);
    input.click();
  });
}

export const hasFiles = event => event.dataTransfer?.types.includes('Files');

/** Los archivos que se soltaron, entrando en las carpetas. Hay que llamarla antes de cualquier `await` del evento. */
export async function dropped(event) {
  const entries = [...event.dataTransfer.items].map(item => item.webkitGetAsEntry?.()).filter(Boolean);
  if (!entries.length) return [...event.dataTransfer.files].map(file => ({ file, path: file.name }));
  const found = [];
  const walk = async (entry, path) => {
    if (entry.isFile) {
      const file = await new Promise((resolve, reject) => entry.file(resolve, reject));
      found.push({ file, path: path + entry.name });
      return;
    }
    const reader = entry.createReader();
    // El navegador entrega la carpeta de a cien.
    for (;;) {
      const some = await new Promise((resolve, reject) => reader.readEntries(resolve, reject));
      if (!some.length) break;
      for (const inner of some) await walk(inner, `${path}${entry.name}/`);
    }
  };
  for (const entry of entries) await walk(entry, '');
  return found;
}

// ── Subir ───────────────────────────────────────────────────────────────────────

async function send(task, conflict) {
  const { store, folder, file } = task, path = [folder, task.path].filter(Boolean).join('/');
  if (file.size > ASK_FIRST) await post(`/api/admin/stores/${store.id}/check`, { path, size: file.size, conflict });
  if (batch.get()?.stopped) throw new Problem('stopped');
  return new Promise((resolve, reject) => {
    const request = new XMLHttpRequest(), target = path.split('/').map(encodeURIComponent).join('/');
    request.open('PUT', `/api/admin/stores/${store.id}/files/${target}?conflict=${conflict}&modified=${file.lastModified}`);
    request.setRequestHeader('x-altoque', '1');
    request.upload.onprogress = event => {
      batch.set(now => now && { ...now, sent: now.sent + event.loaded - task.sent });
      task.sent = event.loaded;
    };
    request.onload = () => (request.status < 300 ? resolve() : reject(problemOf(request.status, request.responseText)));
    request.onerror = () => reject(new Problem('interrupted'));
    request.onabort = () => reject(new Problem('stopped'));
    task.request = request;
    request.send(file);
  });
}

/** Ya hay uno con ese nombre: se pregunta una vez, y la respuesta puede valer para los demás. */
async function resolveConflict(task) {
  if (answer) return answer;
  // Varias subidas chocan a la vez: que pregunte una sola.
  while (asking) await asking;
  if (answer) return answer;
  asking = ask(close => html`<${ConflictSheet} name=${task.path} left=${queue.length + active.size - 1} close=${close} />`);
  const given = await asking;
  asking = null;
  if (given?.all) answer = given.what;
  return given?.what ?? 'skip';
}

function ConflictSheet({ name, left, close }) {
  const [all, setAll] = useState(false), pick = what => () => void close({ what, all });
  return html`<${Sheet} title=${t('Ya existe', 'Already there')} onClose=${pick('skip')}>
    <p>${t(`En el almacén ya hay un «${name}».`, `The library already has “${name}”.`)}</p>
    ${left > 0 && html`<label class="check-line"><input type="checkbox" class="check" checked=${all} onChange=${e => setAll(e.currentTarget.checked)} />
      ${t('Hacer lo mismo con los demás', 'Do the same for the rest')}</label>`}
    <footer class="sheet-actions">
      <${Button} kind="quiet" onClick=${pick('skip')}>${t('Omitir', 'Skip')}<//>
      <${Button} onClick=${pick('rename')}>${t('Guardar los dos', 'Keep both')}<//>
      <${Button} kind="primary" data-focus onClick=${pick('replace')}>${t('Reemplazar', 'Replace')}<//>
    </footer>
  <//>`;
}

async function run(task) {
  let conflict = answer && answer !== 'skip' ? answer : 'ask';
  for (;;) {
    try {
      return await send(task, conflict);
    } catch (problem) {
      if (problem.code !== 'exists') throw problem;
      const what = await resolveConflict(task);
      if (what === 'skip') {
        batch.set(now => now && { ...now, skipped: now.skipped + 1 });
        return undefined;
      }
      batch.set(now => now && { ...now, sent: now.sent - task.sent });
      task.sent = 0;
      conflict = what;
    }
  }
}

function pump() {
  while (active.size < AT_ONCE && queue.length) {
    const task = queue.shift();
    active.add(task);
    run(task)
      .catch(problem => {
        if (problem.code === 'stopped') return;
        batch.set(now => now && { ...now, failed: [...now.failed, { path: task.path, problem }] });
        // Sin disco o sin sesión no tiene sentido seguir con los demás.
        if (['diskFull', 'login', 'denied'].includes(problem.code)) queue = [];
      })
      .finally(() => {
        active.delete(task);
        batch.set(now => now && { ...now, done: now.done + 1, sent: now.sent + task.file.size - task.sent });
        pump();
      });
  }
  if (!active.size && !queue.length) finish();
}

function finish() {
  const ended = batch.get();
  batch.set(null);
  answer = null;
  if (!ended || ended.stopped) return;
  const good = ended.total - ended.failed.length - ended.skipped;
  if (!ended.failed.length && !good) return;
  if (!ended.failed.length) toast(t(`${filesOf(good)} en ${ended.where}`, `${filesOf(good)} added to ${ended.where}`));
  else {
    const [{ path, problem }] = ended.failed, others = ended.failed.length - 1, name = path.split('/').pop();
    toast(`${problem.message.includes(name) ? '' : `${name}: `}${problem.message}${others ? t(` Y ${others} más.`, ` And ${others} more.`) : ''}`, { kind: 'error', ms: 9000 });
  }
}

/** `list` es lo que devuelven `choose` o `dropped`. */
export function upload(store, folder, list) {
  list = list.filter(({ path }) => !/(^|\/)(\.DS_Store|Thumbs\.db|desktop\.ini)$/i.test(path));
  if (!list.length) return;
  const size = list.reduce((sum, { file }) => sum + file.size, 0), where = store.name;
  batch.set(now => ({
    where: now && now.where !== where ? t('los almacenes', 'the libraries') : where,
    total: (now?.total ?? 0) + list.length,
    bytes: (now?.bytes ?? 0) + size,
    sent: now?.sent ?? 0,
    done: now?.done ?? 0,
    failed: now?.failed ?? [],
    skipped: now?.skipped ?? 0,
  }));
  queue.push(...list.map(({ file, path }) => ({ store, folder, file, path, sent: 0 })));
  pump();
}

function stop() {
  batch.set(now => now && { ...now, stopped: true });
  queue = [];
  for (const task of active) task.request?.abort();
}

addEventListener('beforeunload', event => batch.get() && event.preventDefault());

export function UploadBar() {
  const now = batch.use();
  if (!now) return null;
  return html`<div class="upload-bar" role="status">
    <div class="grow">
      <p class="num"><b>${now.total === 1 ? t(`Añadiendo a ${now.where}`, `Adding to ${now.where}`) : t(`Añadiendo ${Math.min(now.done + 1, now.total)} de ${now.total} a ${now.where}`, `Adding ${Math.min(now.done + 1, now.total)} of ${now.total} to ${now.where}`)}</b>
        <span class="soft"> ${bytes(now.sent)} ${t('de', 'of')} ${bytes(now.bytes)}</span></p>
      <${Cord} progress=${now.bytes ? now.sent / now.bytes : now.done / now.total} files=${now.total} label=${t('Avance', 'Progress')} />
    </div>
    <${Button} icon="close" kind="quiet" aria-label=${t('Dejar de añadir', 'Stop adding')} onClick=${stop} />
  </div>`;
}

/** Lo borrado se puede recuperar un momento después, desde el aviso. */
export async function discard(store, items) {
  const gone = await attempt(() => post(`/api/admin/stores/${store.id}/delete`, { paths: items.map(i => i.path) }));
  if (!gone) return;
  const text = items.length === 1 ? t(`«${items[0].name}» está en la papelera`, `“${items[0].name}” is in the trash`) : t(`${items.length} en la papelera`, `${items.length} in the trash`);
  toast(text, {
    action: [t('Deshacer', 'Undo'), () => attempt(() => Promise.all(gone.map(one => post(`/api/admin/stores/${store.id}/trash/${one.id}`))))],
  });
}
