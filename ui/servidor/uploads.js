// Subir archivos a un almacén: arrastrados o elegidos, sueltos o en carpetas, varios a la vez y con el avance a la vista.

import { ask, attempt, Button, Sheet, toast } from '/comun/widgets.js';
import { Cord } from '/comun/cord.js';
import { bytes, count, files as filesOf } from '/comun/format.js';
import { html, shared, t, useEffect, useState } from '/comun/core.js';
import { Icon } from '/comun/icons.js';
import { get, Problem, post, problemOf } from './api.js';

const AT_ONCE = 3;
/** Cuántas veces se corta un archivo antes de darlo por fallido. */
const TRIES = 5;
/** Pasan cuando el servidor se reinicia o la red falla un momento: se espera a que vuelva y se sigue. */
const PASSING = ['offline', 'interrupted', '502', '503', '504'];
/** Les va a pasar a todos: no se sigue con los demás. */
const FOR_ALL = ['diskFull', 'denied'];
/** Desde este tamaño se pregunta antes de mandar: el servidor no puede decir que no a mitad de un archivo sin cortar la conexión. */
const ASK_FIRST = 64 * 1024;

/**
 * Lo que se está subiendo: { where, total, bytes, sent, done, good, waiting }. `waiting` dice que no sale nada más hasta que el
 * servidor conteste o, si es 'login', hasta que se vuelva a entrar.
 */
const batch = shared(null);
/** Lo que no se pudo añadir, hasta que se reintente o se descarte: [{ task, problem }]. */
const failed = shared([]);
let queue = [], active = new Set(), answer = null, asking = null, afterwards = null;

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
  if (file.size > ASK_FIRST) await post(`/api/admin/stores/${store.id}/check`, { path, size: file.size, modified: file.lastModified, conflict });
  if (task.stopped) throw new Problem('stopped');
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

/** Lo que se había mandado deja de contar: ese archivo empieza de nuevo. */
function rewind(task) {
  batch.set(now => now && { ...now, sent: now.sent - task.sent });
  task.sent = 0;
}

/** Dice si quedó en el almacén. */
async function run(task) {
  let conflict = answer && answer !== 'skip' ? answer : 'ask';
  for (;;) {
    try {
      await send(task, conflict);
      return true;
    } catch (problem) {
      if (problem.code !== 'exists') throw problem;
      // Había llegado entero: lo que se perdió en el corte fue la respuesta.
      if (task.cuts && problem.detail === 'same') return true;
      const what = await resolveConflict(task);
      if (what === 'skip') return false;
      rewind(task);
      conflict = what;
    }
  }
}

/** Si se borró, se movió o está bloqueado, el navegador lo cuenta igual que un corte. Uno borrado se lee como si estuviera vacío. */
const isReadable = ({ file, size }) => file.slice(0, 1).arrayBuffer().then(start => start.byteLength > 0 || !size, () => false);

async function work(task) {
  let problem = null, good = false;
  try {
    good = await run(task);
  } catch (error) {
    problem = PASSING.includes(error.code) && !(await isReadable(task)) ? new Problem('unreadable') : error;
  }
  active.delete(task);
  const signedOut = problem?.code === 'login';
  if (!task.stopped && (signedOut || (PASSING.includes(problem?.code) && ++task.cuts < TRIES))) {
    rewind(task);
    queue.unshift(task);
    hold(signedOut);
    return;
  }
  batch.set(now => now && { ...now, done: now.done + 1, good: now.good + good, sent: now.sent + task.size - task.sent });
  if (problem && !task.stopped) {
    const lost = FOR_ALL.includes(problem.code) ? [task, ...queue.splice(0)] : [task];
    failed.set(list => [...list, ...lost.map(task => ({ task, problem }))]);
  }
  pump();
}

function pump() {
  if (batch.get()?.waiting) return;
  while (active.size < AT_ONCE && queue.length) {
    const task = queue.shift();
    active.add(task);
    work(task);
  }
  if (!active.size && !queue.length) finish();
}

/** Nada más sale hasta que el servidor conteste, o hasta que se vuelva a entrar. */
async function hold(signedOut) {
  if (signedOut) batch.set(now => now && { ...now, waiting: 'login' });
  if (!batch.get() || batch.get().waiting) return;
  const turn = {};
  batch.set(now => ({ ...now, waiting: turn }));
  for (let pause = 1000; ; pause = Math.min(pause * 1.5, 15_000)) {
    await new Promise(done => setTimeout(done, pause));
    if (batch.get()?.waiting !== turn) return;
    if (await get('/api/admin/state').then(() => true, () => false)) break;
  }
  goOn(turn);
}

function goOn(turn) {
  if (batch.get()?.waiting !== turn) return;
  batch.set(now => ({ ...now, waiting: null }));
  pump();
}

function finish() {
  const ended = batch.get();
  if (!ended) return;
  batch.set(null);
  answer = null;
  if (ended.good) toast(t(`${filesOf(ended.good)} en ${ended.where}`, `${filesOf(ended.good)} added to ${ended.where}`));
  rest();
}

/** Lo que recarga la página perdería lo que falta por añadir. Se hace cuando no quede nada, o ya si no hay nada. */
export function whenIdle(act) {
  if (batch.get() || failed.get().length) afterwards = act;
  else act();
}

// Con tiempo para leer cómo terminó.
const rest = () => afterwards && setTimeout(() => whenIdle(afterwards), 4000);

function enqueue(tasks) {
  const size = tasks.reduce((sum, task) => sum + task.size, 0), names = new Set(tasks.map(({ store }) => store.name));
  batch.set(now => ({
    ...(now ?? { total: 0, bytes: 0, sent: 0, done: 0, good: 0, waiting: null }),
    where: names.size > 1 || (now && !names.has(now.where)) ? t('los almacenes', 'the libraries') : tasks[0].store.name,
    total: (now?.total ?? 0) + tasks.length,
    bytes: (now?.bytes ?? 0) + size,
  }));
  queue = queue.concat(tasks);
  pump();
}

/** `list` es lo que devuelven `choose` o `dropped`. */
export function upload(store, folder, list) {
  const tasks = list
    .filter(({ path }) => !/(^|\/)(\.DS_Store|Thumbs\.db|desktop\.ini)$/i.test(path))
    .map(({ file, path }) => ({ store, folder, file, path, size: file.size, sent: 0, cuts: 0 }));
  if (tasks.length) enqueue(tasks);
}

function retry() {
  const tasks = failed.get().map(({ task }) => ({ ...task, sent: 0, cuts: 0 }));
  failed.set([]);
  if (tasks.length) enqueue(tasks);
}

function dismiss() {
  failed.set([]);
  rest();
}

function stop() {
  queue = [];
  for (const task of active) {
    task.stopped = true;
    task.request?.abort();
  }
  batch.set(now => now && { ...now, good: 0, waiting: null });
  pump();
}

addEventListener('beforeunload', event => batch.get() && event.preventDefault());

export function UploadBar() {
  const now = batch.use(), lost = failed.use();
  // Esta barra vuelve a aparecer al entrar de nuevo.
  useEffect(() => goOn('login'), []);
  if (!now) return lost.length > 0 && html`<${FailedBar} lost=${lost} />`;
  return html`<div class="upload-bar" role="status">
    <div class="grow">
      <p class="num"><b>${now.total === 1 ? t(`Añadiendo a ${now.where}`, `Adding to ${now.where}`) : t(`Añadiendo ${Math.min(now.done + 1, now.total)} de ${now.total} a ${now.where}`, `Adding ${Math.min(now.done + 1, now.total)} of ${now.total} to ${now.where}`)}</b>
        <span class="soft"> ${now.waiting ? t('Sin conexión. Sigue solo cuando vuelva.', "No connection. It'll go on when it's back.") : `${bytes(now.sent)} ${t('de', 'of')} ${bytes(now.bytes)}`}</span></p>
      <${Cord} progress=${now.bytes ? now.sent / now.bytes : now.done / now.total} files=${now.total} state=${now.waiting ? 'pause' : 'run'} label=${t('Avance', 'Progress')} />
      ${lost.length > 0 && html`<button type="button" class="upload-lost" onClick=${showFailed}>${notAdded(lost.length)}</button>`}
    </div>
    <${Button} icon="close" kind="quiet" aria-label=${t('Dejar de añadir', 'Stop adding')} onClick=${stop} />
  </div>`;
}

const notAdded = number => (number === 1 ? t('1 archivo no se añadió', "1 file wasn't added") : t(`${count(number)} archivos no se añadieron`, `${count(number)} files weren't added`));

/** Queda a la vista hasta que se decida qué hacer: un aviso que se va solo no lo ve quien dejó subiendo una carpeta. */
function FailedBar({ lost }) {
  const [{ task, problem }] = lost, name = task.path.split('/').pop();
  return html`<div class="upload-bar" role="alert">
    <div class="grow">
      <p><b>${lost.length === 1 ? t(`«${name}» no se añadió`, `“${name}” wasn't added`) : notAdded(lost.length)}</b></p>
      <p class="soft">${lost.length === 1 ? problem.message : html`<button type="button" class="upload-lost" onClick=${showFailed}>${t('Ver cuáles y por qué', 'See which and why')}</button>`}</p>
    </div>
    <${Button} size="small" onClick=${retry}>${t('Reintentar', 'Try again')}<//>
    <${Button} icon="close" kind="quiet" aria-label=${t('Descartar', 'Dismiss')} onClick=${dismiss} />
  </div>`;
}

const SHOWN = 200;

function showFailed() {
  const lost = failed.get();
  ask(close => html`<${FailedSheet} lost=${lost} close=${close} />`);
}

function FailedSheet({ lost, close }) {
  return html`<${Sheet} title=${notAdded(lost.length)} onClose=${close} wide>
    <ul class="trash">${lost.slice(0, SHOWN).map(
      ({ task, problem }) => html`<li key=${task.path}><${Icon} name="file" />
        <span class="grow"><b class="ellipsis">${task.path}</b><span class="soft">${problem.message}</span></span></li>`,
    )}</ul>
    ${lost.length > SHOWN && html`<p class="soft">${t(`Y ${count(lost.length - SHOWN)} más.`, `And ${count(lost.length - SHOWN)} more.`)}</p>`}
    <footer class="sheet-actions">
      <${Button} onClick=${() => void close()}>${t('Cerrar', 'Close')}<//>
      <${Button} kind="primary" data-focus onClick=${() => {
        close();
        retry();
      }}>${t('Reintentar', 'Try again')}<//>
    </footer>
  <//>`;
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
