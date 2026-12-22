// Los almacenes desde el lado de quien administra: crearlos, llenarlos y ordenarlos.

import { html, t, useEffect, useState } from '/comun/core.js';
import { Browser, StoreTile } from '/comun/browser.js';
import { ago, bytes } from '/comun/format.js';
import { Icon } from '/comun/icons.js';
import { Button, Field, Sheet, Switch, ask, attempt, confirm, copyText, fail, openMenu, prompt } from '/comun/widgets.js';
import { get, go, post, remove, source } from './api.js';
import { overview, refresh, versions } from './state.js';
import { choose, discard, dropped, hasFiles, upload } from './uploads.js';

const api = (store, rest = '') => `/api/admin/stores/${store.id}${rest}`;

// ── Crear y ajustar ─────────────────────────────────────────────────────────────

function StoreSheet({ store, close }) {
  const [name, setName] = useState(store?.name ?? ''), [description, setDescription] = useState(store?.description ?? '');
  const [membersOnly, setMembersOnly] = useState(store?.membersOnly ?? false), [only, setOnly] = useState((store?.only ?? []).join(', '));
  const [folder, setFolder] = useState(''), [error, setError] = useState(''), [busy, setBusy] = useState(false);
  const bind = set => e => set(e.currentTarget.value);
  const submit = async event => {
    event.preventDefault();
    setBusy(true);
    try {
      const kinds = only.split(/[\s,;]+/).map(k => k.replace(/^[*.]+/, '')).filter(Boolean);
      const saved = await post(store ? api(store) : '/api/admin/stores', { name, description, membersOnly, only: kinds, ...(store ? {} : { folder }) });
      close(saved?.id ?? true);
    } catch (problem) {
      setError(problem.message);
      setBusy(false);
    }
  };
  return html`<${Sheet} title=${store ? t('Ajustes del almacén', 'Library settings') : t('Nuevo almacén', 'New library')} onClose=${() => close(null)}>
    <form onSubmit=${submit}>
      <${Field} label=${t('Nombre', 'Name')}><input data-focus value=${name} onInput=${bind(setName)} maxlength="40" placeholder=${t('Por ejemplo, Plantillas', 'For example, Templates')} /><//>
      <${Field} label=${t('Descripción', 'Description')} hint=${t('Opcional. Se ve al abrirlo.', 'Optional. Shown when it’s opened.')}><input value=${description} onInput=${bind(setDescription)} maxlength="300" /><//>
      <${Switch} label=${t('Solo para equipos unidos', 'Only for devices that joined')} hint=${t('Los demás de la red no lo verán.', "Others on the network won't see it.")} checked=${membersOnly} onChange=${setMembersOnly} />
      <details open=${!!only}>
        <summary>${t('Más opciones', 'More options')}</summary>
        <${Field} label=${t('Aceptar solo estos tipos', 'Accept only these types')} hint=${t('Extensiones separadas por comas, como pdf, docx. Vacío: cualquiera.', 'Extensions separated by commas, like pdf, docx. Empty: any.')}>
          <input value=${only} onInput=${bind(setOnly)} autocapitalize="off" spellcheck=${false} /><//>
        ${store
          ? html`<${Field} label=${t('Carpeta en el servidor', 'Folder on the server')}><button type="button" class="copyable" onClick=${() => copyText(store.folder)}>${store.folder}</button><//>`
          : html`<${Field} label=${t('Compartir una carpeta que ya existe', 'Share a folder that already exists')} hint=${t('La ruta completa en el servidor. Vacío: se crea una nueva.', 'The full path on the server. Empty: a new one is created.')}>
              <input value=${folder} onInput=${bind(setFolder)} autocapitalize="off" spellcheck=${false} placeholder="D:\\Plantillas" /><//>`}
      </details>
      ${error && html`<p class="field-error" role="alert">${error}</p>`}
      <footer class="sheet-actions">
        <${Button} onClick=${() => void close(null)}>${t('Cancelar', 'Cancel')}<//>
        <${Button} kind="primary" type="submit" busy=${busy} disabled=${!name.trim()}>${store ? t('Guardar', 'Save') : t('Crear almacén', 'Create library')}<//>
      </footer>
    </form>
  <//>`;
}

export async function createStore() {
  const id = await ask(close => html`<${StoreSheet} close=${close} />`);
  if (id) go('almacenes', id);
}

const editStore = store => ask(close => html`<${StoreSheet} store=${store} close=${close} />`);

async function removeStore(store) {
  const sure = await confirm({
    title: t(`Quitar «${store.name}»`, `Remove “${store.name}”`),
    text: store.external
      ? t('Dejará de compartirse. La carpeta y sus archivos se quedan como están.', 'It will stop being shared. The folder and its files stay as they are.')
      : t('Nadie más podrá verlo. Sus archivos se guardan 30 días en la carpeta de datos del servidor, por si acaso.', "Nobody will see it anymore. Its files are kept for 30 days in the server's data folder, just in case."),
    action: t('Quitar almacén', 'Remove library'),
  });
  if (sure && (await attempt(() => remove(api(store))))) go('almacenes');
}

// ── Papelera ────────────────────────────────────────────────────────────────────

function Trash({ store, close }) {
  const [items, setItems] = useState(null);
  const load = () => get(api(store, '/trash')).then(setItems, fail);
  useEffect(() => void load(), []);
  const act = work => attempt(work).then(load);
  return html`<${Sheet} title=${t(`Papelera de ${store.name}`, `${store.name} trash`)} onClose=${close} wide>
    ${items?.length === 0 && html`<p class="soft">${t('Está vacía.', "It's empty.")}</p>`}
    ${items?.length > 0 &&
    html`<p class="soft">${t('Lo que se elimina se guarda aquí 30 días.', 'Deleted files are kept here for 30 days.')}</p>
      <ul class="trash">${items.map(
        item => html`<li key=${item.id}><${Icon} name=${item.dir ? 'folder' : 'file'} />
          <span class="grow"><b class="ellipsis">${item.path}</b><span class="soft">${bytes(item.size)}, ${ago(item.at)}</span></span>
          <${Button} size="small" onClick=${() => act(() => post(api(store, `/trash/${item.id}`)))}>${t('Restaurar', 'Restore')}<//>
          <${Button} size="small" kind="quiet" icon="trash" aria-label=${t('Eliminar para siempre', 'Delete forever')} onClick=${() => act(() => remove(api(store, `/trash/${item.id}`)))} />
        </li>`,
      )}</ul>
      <footer class="sheet-actions"><${Button} kind="danger" onClick=${async () => {
        const sure = await confirm({ title: t('Vaciar la papelera', 'Empty the trash'), text: t('Esto no se puede deshacer.', "This can't be undone."), action: t('Vaciar', 'Empty') });
        if (sure) await act(() => remove(api(store, '/trash')));
      }}>${t('Vaciar la papelera', 'Empty the trash')}<//></footer>`}
  <//>`;
}

const openTrash = store => ask(close => html`<${Trash} store=${store} close=${close} />`);

// ── Mover ───────────────────────────────────────────────────────────────────────

function FolderPicker({ store, items, start, close }) {
  const [path, setPath] = useState(start), [folders, setFolders] = useState(null);
  useEffect(() => {
    source.list(store.id, { path, limit: 500 }).then(page => setFolders(page.items.filter(i => i.dir && !items.some(m => m.path === i.path))), fail);
  }, [path]);
  const up = path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : '', here = path.split('/').pop() || store.name;
  return html`<${Sheet} title=${t('Mover a…', 'Move to…')} onClose=${() => close(null)}>
    <div class="picker">
      <p class="picker-here">${path && html`<${Button} icon="chevronLeft" kind="quiet" size="small" aria-label=${t('Subir', 'Up')} onClick=${() => void setPath(up)} />`}<b>${here}</b></p>
      <ul>${folders?.map(f => html`<li key=${f.path}><button type="button" onClick=${() => setPath(f.path)}><${Icon} name="folder" />${f.name}<${Icon} name="chevronRight" size="16" /></button></li>`)}
        ${folders?.length === 0 && html`<li class="soft">${t('No hay más carpetas aquí.', 'No more folders here.')}</li>`}</ul>
    </div>
    <footer class="sheet-actions">
      <${Button} icon="folderPlus" onClick=${async () => {
        const name = await newFolder(store, path);
        if (name) setPath(path ? `${path}/${name}` : name);
      }}>${t('Carpeta nueva', 'New folder')}<//>
      <${Button} kind="primary" disabled=${path === start} onClick=${() => void close(path)}>${t('Mover aquí', 'Move here')}<//>
    </footer>
  <//>`;
}

const newFolder = (store, path) =>
  prompt({
    title: t('Carpeta nueva', 'New folder'),
    label: t('Nombre', 'Name'),
    action: t('Crear', 'Create'),
    save: name => post(api(store, '/folder'), { path: path ? `${path}/${name}` : name }),
  });

/** De uno en uno: si alguno choca con otro del mismo nombre, se pregunta por ese. */
async function moveTo(store, items, to) {
  for (const { path, name } of items) {
    try {
      await post(api(store, '/move'), { paths: [path], to });
    } catch (problem) {
      if (problem.code !== 'exists') return fail(problem);
      const conflict = await ask(
        close => html`<${Sheet} title=${t('Ya existe', 'Already there')} onClose=${() => close(null)}>
          <p>${t(`En esa carpeta ya hay un «${name}».`, `That folder already has “${name}”.`)}</p>
          <footer class="sheet-actions">
            <${Button} onClick=${() => void close('rename')}>${t('Guardar los dos', 'Keep both')}<//>
            <${Button} kind="primary" onClick=${() => void close('replace')}>${t('Reemplazar', 'Replace')}<//>
          </footer><//>`,
      );
      if (conflict) await attempt(() => post(api(store, '/move'), { paths: [path], to, conflict }));
    }
  }
  return undefined;
}

const edit = {
  moveTo,
  remove: discard,
  rename: (store, item) =>
    prompt({
      title: t('Cambiar nombre', 'Rename'),
      label: t('Nombre', 'Name'),
      value: item.name,
      // Queda elegido el nombre sin la extensión, como en el explorador.
      select: item.dir || item.name.lastIndexOf('.') < 1 ? item.name.length : item.name.lastIndexOf('.'),
      action: t('Cambiar', 'Rename'),
      save: name => post(api(store, '/move'), { paths: [item.path], name }),
    }),
  async move(store, items, path) {
    const to = await ask(close => html`<${FolderPicker} store=${store} items=${items} start=${path} close=${close} />`);
    if (to !== null) await moveTo(store, items, to);
  },
  pin: (store, items, pinned) => attempt(() => post(api(store, '/pin'), { paths: items.map(i => i.path), pinned })),
  empty: (store, path) => html`<h2>${path ? t('Esta carpeta está vacía', 'This folder is empty') : t(`${store.name} está vacío`, `${store.name} is empty`)}</h2>
    <p>${t('Arrastra archivos o carpetas hasta aquí. Quienes estén en la red los verán al momento.', 'Drag files or folders here. Everyone on the network will see them right away.')}</p>
    <${Button} kind="primary" icon="plus" onClick=${async () => upload(store, path, await choose())}>${t('Añadir archivos', 'Add files')}<//>`,
};

const link = (store, item) => {
  const path = item ? `/${item.path.split('/').map(encodeURIComponent).join('/')}` : '';
  copyText(`${overview.get().addresses[0] || location.origin}/#/ver/${store.id}${path}`, t('Enlace copiado', 'Link copied'));
};

const storeMenu = (store, inside) => [
  !inside && { icon: 'folder', text: t('Abrir', 'Open'), run: () => go('almacenes', store.id) },
  { icon: 'link', text: t('Copiar enlace', 'Copy link'), run: () => link(store) },
  { icon: 'settings', text: t('Ajustes del almacén', 'Library settings'), run: () => editStore(store) },
  { icon: 'trash', text: t('Papelera', 'Trash'), run: () => openTrash(store) },
  { icon: 'close', text: t('Quitar almacén', 'Remove library'), danger: true, run: () => removeStore(store) },
];

// ── Las fichas ──────────────────────────────────────────────────────────────────

let moving = null;

/** Todas las fichas. Se les sueltan archivos encima, y arrastrándolas se cambian de orden. */
export function StoreTiles({ hub }) {
  const [over, setOver] = useState(null);
  if (!hub.stores.length) {
    return html`<div class="empty framed">
      <h2>${t('Comparte archivos con toda la red', 'Share files with the whole network')}</h2>
      <p>${t('Lo que pongas en un almacén lo podrá ver y descargar cualquiera. Cambiarlo, solo tú.', 'Anyone can see and download what you put in a library. Only you can change it.')}</p>
      <${Button} kind="primary" icon="plus" onClick=${() => void createStore()}>${t('Crear un almacén', 'Create a library')}<//>
    </div>`;
  }
  const reorder = (id, before) => {
    const ids = hub.stores.map(s => s.id).filter(i => i !== id);
    ids.splice(ids.indexOf(before) + (hub.stores.findIndex(s => s.id === id) < hub.stores.findIndex(s => s.id === before) ? 1 : 0), 0, id);
    attempt(() => post('/api/admin/stores/order', { ids }));
  };
  return html`<ul class="stores">${hub.stores.map(
    store => html`<${StoreTile} key=${store.id} store=${store} onOpen=${() => go('almacenes', store.id)} class=${over === store.id && 'over'} draggable
      onDragStart=${e => {
        moving = store.id;
        e.dataTransfer.effectAllowed = 'move';
      }}
      onDragEnd=${() => (moving = null)}
      onDragOver=${e => {
        if (!hasFiles(e) && (!moving || moving === store.id)) return;
        e.preventDefault();
        setOver(store.id);
      }}
      onDragLeave=${e => e.currentTarget.contains(e.relatedTarget) || setOver(null)}
      onDrop=${async e => {
        e.preventDefault();
        setOver(null);
        if (hasFiles(e)) upload(store, '', await dropped(e));
        else if (moving) reorder(moving, store.id);
      }}
      onContextMenu=${e => (e.preventDefault(), openMenu(e, storeMenu(store)))}>
      <${Button} icon="more" kind="quiet" size="small" aria-label=${t(`Acciones de ${store.name}`, `${store.name} actions`)} onClick=${e => void openMenu(e.currentTarget, storeMenu(store))} />
    <//>`,
  )}</ul>`;
}

export function Stores({ hub, id, path }) {
  const changes = versions.use(), [over, setOver] = useState(false);
  const store = hub.stores.find(s => s.id === id);
  if (!store) {
    return html`<div class="section-head"><h1 class="grow">${t('Almacenes', 'Libraries')}</h1>
        ${hub.stores.length > 0 && html`<${Button} kind="primary" icon="plus" onClick=${() => void createStore()}>${t('Nuevo almacén', 'New library')}<//>`}</div>
      <${StoreTiles} hub=${hub} />
      ${hub.freeBytes !== null && hub.stores.length > 0 && html`<p class="soft">${t(`Quedan ${bytes(hub.freeBytes)} libres en el servidor.`, `${bytes(hub.freeBytes)} free on the server.`)}</p>`}`;
  }
  const add = async folder => upload(store, path, await choose(folder));
  const tools = html`<${Button} kind="primary" icon="plus" onClick=${e =>
      void openMenu(e.currentTarget, [
        { icon: 'file', text: t('Archivos', 'Files'), run: () => add(false) },
        { icon: 'folder', text: t('Una carpeta entera', 'A whole folder'), run: () => add(true) },
        { icon: 'folderPlus', text: t('Carpeta nueva', 'New folder'), run: () => newFolder(store, path) },
      ])}>${t('Añadir', 'Add')}<//>
    <${Button} icon="more" kind="quiet" aria-label=${t('Más acciones', 'More actions')} onClick=${e => void openMenu(e.currentTarget, storeMenu(store, true))} />`;
  return html`<div class="drop-zone" onDragOver=${e => hasFiles(e) && (e.preventDefault(), setOver(true))}
    onDragLeave=${e => e.currentTarget.contains(e.relatedTarget) || setOver(false)}
    onDrop=${async e => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      setOver(false);
      upload(store, path, await dropped(e));
    }}>
    ${store.missing &&
    html`<div class="notice"><${Icon} name="alert" /><p class="grow">${t(`No se encuentra la carpeta ${store.folder}. ¿Está conectado ese disco?`, `The folder ${store.folder} can't be found. Is that drive connected?`)}</p>
      <${Button} size="small" onClick=${refresh}>${t('Comprobar', 'Check')}<//></div>`}
    <${Browser} key=${store.id} source=${{ ...source, link }} store=${store} path=${path} edit=${edit} version=${changes[store.id]} tools=${tools}
      onPath=${to => go('almacenes', store.id, to)} onBack=${() => go('almacenes')} />
    ${over && html`<div class="drop-here"><p>${t('Suelta para añadir a', 'Drop to add to')} <b>${path.split('/').pop() || store.name}</b></p></div>`}
  </div>`;
}

