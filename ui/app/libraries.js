// Los almacenes del servidor de la red: para mirar y descargar. Solo quien administra el servidor puede cambiarlos.

import { html, t, useMemo } from '/comun/core.js';
import { Browser, StoreTile } from '/comun/browser.js';
import { Chasqui } from '/comun/chasqui.js';
import { Icon } from '/comun/icons.js';
import { Button, Sheet, ask, attempt, toast } from '/comun/widgets.js';
import { call, hubs, tell } from './bridge.js';
import { PageHead } from './header.js';
import { go } from './route.js';
import { Moving } from './transfers.js';

const encoded = path => path.split('/').map(encodeURIComponent).join('/');

/** De dónde saca los archivos el explorador de almacenes: el programa se los pide al servidor por su conexión cifrada. */
const source = hub => {
  const url = (kind, store, item) => `/store/${hub}/${encodeURIComponent(store.id)}/${kind}/${encoded(item.path)}?v=${Date.parse(item.modified)}`;
  return {
    list: (store, query) => call('store_items', { hub, store, query }),
    raw: (store, item) => url('raw', store, item),
    thumb: (store, item) => url('thumb', store, item),
    download: async (store, items) => {
      if (await tell('store_download', { hub, store: store.id, paths: items.map(item => item.path) })) toast(t('Descargando en tu carpeta de recibidos', 'Downloading to your received files folder'));
    },
  };
};

/** Antes de unirse se dice claro qué va a poder ver quien administra. */
function JoinSheet({ hub, close }) {
  const sees = (icon, text) => html`<li><${Icon} name=${icon} /><span>${text}</span></li>`;
  return html`<${Sheet} title=${t(`Unirte a ${hub.name}`, `Join ${hub.name}`)} onClose=${() => close(false)}>
    <ul class="sees">
      ${sees('store', t('Verás todos sus almacenes, también los que son solo para miembros.', "You'll see all its libraries, including the members-only ones."))}
      ${sees('eye', t('El administrador verá qué archivos envías, a quién, cuándo y cuánto pesan, y podrá detener un envío.', "Its admin will see which files you send, to whom, when and how big they are, and can stop a transfer."))}
      ${sees('lock', t('Nadie más puede abrir tus archivos ni leer tus mensajes: siguen yendo cifrados de tu equipo al otro.', 'Nobody else can open your files or read your messages: they still travel encrypted from your device to the other.'))}
    </ul>
    <footer class="sheet-actions"><${Button} onClick=${() => void close(false)}>${t('Ahora no', 'Not now')}<//>
      <${Button} kind="primary" data-focus onClick=${async () => close(!!(await attempt(() => call('hub_join', { hub: hub.id }))))}>${t('Pedir unirme', 'Ask to join')}<//></footer>
  <//>`;
}

export const join = hub => ask(close => html`<${JoinSheet} hub=${hub} close=${close} />`);

function Membership({ hub }) {
  if (hub.membership === 'pending') {
    return html`<div class="banner"><${Icon} name="clock" />
      <p class="grow">${t('Falta que te acepten. El administrador debe ver este número:', "Waiting to be accepted. The admin should see this number:")} <b class="num">${hub.code}</b></p>
      <div class="banner-actions"><${Button} size="small" kind="quiet" onClick=${() => tell('hub_leave')}>${t('Cancelar', 'Cancel')}<//></div></div>`;
  }
  if (hub.membership === 'member' || !hub.online) return null;
  return html`<div class="banner"><${Icon} name="server" /><p class="grow">${t('Estás viendo como invitado.', "You're browsing as a guest.")}</p>
    <div class="banner-actions"><${Button} size="small" kind="primary" onClick=${() => join(hub)}>${t('Unirme', 'Join')}<//></div></div>`;
}

/** Los servidores de esta red y sus almacenes. */
export function StoreList() {
  const list = hubs.use();
  return list.map(hub => html`<section key=${hub.id} class="hub">
    <div class="block-head"><h2 class="ellipsis">${hub.name}</h2>
      ${hub.admin && hub.online && html`<${Button} kind="quiet" size="small" icon="settings" onClick=${() => tell('open_hub_page', { hub: hub.id, admin: true })}>${t('Administrar', 'Manage')}<//>`}</div>
    <${Membership} hub=${hub} />
    ${!hub.online
      ? html`<p class="soft">${t('No se ve en esta red ahora mismo.', "It can't be seen on this network right now.")}</p>`
      : hub.stores.length
        ? html`<ul class="stores">${hub.stores.map(store => html`<${StoreTile} key=${store.id} store=${store} onOpen=${() => go('almacen', hub.id, store.id)} />`)}</ul>`
        : html`<div class="empty"><${Chasqui} size="104" /><p>${t('Todavía no tiene almacenes.', 'It has no libraries yet.')}</p></div>`}
  </section>`);
}

export function Library({ hub: id, store: storeId, path }) {
  const hub = hubs.use().find(h => h.id === id), store = hub?.stores.find(s => s.id === storeId), from = useMemo(() => source(id), [id]);
  const to = place => go('almacen', id, storeId, ...place.split('/')), back = () => go('almacenes');
  return html`<${PageHead} title=${store?.name ?? ''} onBack=${path ? () => to(path.split('/').slice(0, -1).join('/')) : back} />
    <main class="scroll library">
      ${store
        ? html`<${Browser} untitled source=${from} store=${store} path=${path} version=${Date.parse(store.updated) || 0} onPath=${to} />`
        : html`<div class="empty tall"><${Chasqui} state="error" size="120" /><p>${t('Este almacén ya no está disponible.', 'This library is no longer available.')}</p><${Button} onClick=${back}>${t('Volver', 'Back')}<//></div>`}
    </main>
    <${Moving} />`;
}
