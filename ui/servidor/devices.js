// Los equipos unidos: quiénes son, si están conectados y qué se les permite.

import { cls, html, t, useEffect, useRef, useTick } from '/comun/core.js';
import { Avatar } from '/comun/avatars.js';
import { ago, count, dayName, plural } from '/comun/format.js';
import { Icon } from '/comun/icons.js';
import { Button, attempt, confirm, openMenu, prompt } from '/comun/widgets.js';
import { go, post, remove } from './api.js';
import { Requests } from './home.js';
import { members, nameOf, waiting } from './state.js';

const api = device => `/api/admin/devices/${device.id}`;
const osIcon = os => (/android|ios/i.test(os) ? 'smartphone' : 'monitor');
const osName = os => ({ windows: 'Windows', macos: 'macOS', linux: 'Linux', android: 'Android' })[os.toLowerCase()] || os;

const actions = device => [
  { icon: 'history', text: t('Ver su actividad', 'See its activity'), run: () => go('actividad', device.id) },
  {
    icon: 'pencil',
    text: t('Cambiar nombre', 'Rename'),
    run: () =>
      prompt({
        title: t(`¿Cómo llamas a ${device.name}?`, `What do you call ${device.name}?`),
        label: t('Nombre en el servidor', 'Name on the server'),
        value: nameOf(device),
        action: t('Guardar', 'Save'),
        save: label => post(api(device), { label: label === device.name ? '' : label }),
      }),
  },
  {
    icon: device.admin ? 'close' : 'key',
    text: device.admin ? t('Quitar permiso de administrador', 'Stop letting it manage') : t('Hacer administrador', 'Let it manage'),
    run: async () => {
      const sure =
        device.admin ||
        (await confirm({
          title: t(`Dejar que ${nameOf(device)} administre`, `Let ${nameOf(device)} manage`),
          text: t('Podrá cambiar los almacenes, las reglas y los equipos desde su app, sin contraseña.', 'It will be able to change libraries, rules and devices from its app, without a password.'),
          action: t('Permitir', 'Allow'),
          danger: false,
        }));
      if (sure) await attempt(() => post(api(device), { admin: !device.admin }));
    },
  },
  {
    icon: 'trash',
    text: t('Quitar del servidor', 'Remove from the server'),
    danger: true,
    run: async () => {
      const sure = await confirm({
        title: t(`Quitar a ${nameOf(device)}`, `Remove ${nameOf(device)}`),
        text: t('Dejará de ver los almacenes para equipos unidos y su actividad ya no se registrará. Puede volver a pedir unirse.', "It won't see libraries for joined devices and its activity won't be recorded. It can ask to join again."),
        action: t('Quitar', 'Remove'),
      });
      if (sure) await attempt(() => remove(api(device)));
    },
  },
];

function Row({ device, focus }) {
  const ref = useRef();
  useEffect(() => {
    if (focus) ref.current.scrollIntoView({ block: 'center' });
  }, [focus]);
  return html`<li ref=${ref} class=${cls('row', focus && 'focus')} onContextMenu=${e => (e.preventDefault(), openMenu(e, actions(device)))}>
    <${Avatar} id=${device.avatar} color=${device.color} name=${device.name} size="48" asleep=${!device.online} />
    <span class="grow">
      <span class="row-title"><b class="ellipsis">${nameOf(device)}</b>${device.admin && html`<span class="badge"><${Icon} name="key" size="13" />${t('Administrador', 'Manages')}</span>`}</span>
      <span class="soft ellipsis row-sub">${device.label ? t(`Se presenta como ${device.name}`, `Calls itself ${device.name}`) : t(`Unido desde ${dayName(device.since)}`, `Joined ${dayName(device.since)}`)}</span>
    </span>
    <span class="row-extra soft"><${Icon} name=${osIcon(device.os)} size="16" />${osName(device.os)}, ${device.version}</span>
    <span class="row-state">${device.online ? html`<span class="online">${t('Conectado', 'Online')}</span>` : html`<span class="soft">${t('Visto', 'Seen')} ${ago(device.seen)}</span>`}</span>
    <${Button} icon="more" kind="quiet" size="small" aria-label=${t(`Acciones de ${nameOf(device)}`, `${nameOf(device)} actions`)} onClick=${e => void openMenu(e.currentTarget, actions(device))} />
  </li>`;
}

export function Devices({ hub, id }) {
  useTick(60_000);
  const joined = [...members(hub)].sort((a, b) => b.online - a.online || nameOf(a).localeCompare(nameOf(b)));
  return html`<h1>${t('Equipos', 'Devices')}</h1>
    <${Requests} hub=${hub} />
    ${joined.length
      ? html`<ul class="rows">${joined.map(device => html`<${Row} key=${device.id} device=${device} focus=${device.id === id} />`)}</ul>`
      : !waiting(hub).length &&
        html`<div class="empty framed"><h2>${t('Nadie se ha unido todavía', 'Nobody has joined yet')}</h2>
          <p>${t(`En la app de Al Toque, toca ${hub.name} y pide unirte. La solicitud aparecerá aquí.`, `In the Al Toque app, tap ${hub.name} and ask to join. The request will show up here.`)}</p></div>`}
    ${hub.guests > 0 && html`<p class="soft">${t(`Hay además ${plural(hub.guests, 'equipo conectado', 'equipos conectados')} sin unirse: solo ven los almacenes abiertos a todos.`, `There ${hub.guests === 1 ? 'is' : 'are'} also ${count(hub.guests)} connected without joining: they only see libraries open to everyone.`)}</p>`}`;
}
