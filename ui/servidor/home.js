// Inicio: quién quiere entrar, cómo va el día, qué se está enviando y los almacenes a mano.

import { html, t, useTick } from '/comun/core.js';
import { Avatar } from '/comun/avatars.js';
import { Chasqui } from '/comun/chasqui.js';
import { Cord } from '/comun/cord.js';
import { bytes, count, duration, plural, some, speed } from '/comun/format.js';
import { Button, attempt, copyText } from '/comun/widgets.js';
import { go, post, remove } from './api.js';
import { Legend, Quipu, envios } from './quipu.js';
import { members, nameOf, person, today, waiting } from './state.js';
import { StoreTiles, createStore } from './stores.js';

const accept = id => attempt(() => post('/api/admin/devices/accept', id ? { id } : {}));

export function Requests({ hub }) {
  const list = waiting(hub);
  if (!list.length) return null;
  return html`<section class="requests">
    <div class="section-head">
      <div class="grow">
        <h2>${list.length === 1 ? t(`${nameOf(list[0])} quiere unirse`, `${nameOf(list[0])} wants to join`) : t(`${count(list.length)} equipos quieren unirse`, `${count(list.length)} devices want to join`)}</h2>
        <p class="soft">${t('Acepta si el código es el mismo que ve esa persona en su pantalla.', 'Accept if the code matches the one on their screen.')}</p>
      </div>
      ${list.length > 1 && html`<${Button} size="small" onClick=${() => accept()}>${t('Aceptar a todos', 'Accept all')}<//>`}
    </div>
    <ul>${list.map(
      device => html`<li key=${device.id} class="request">
        <${Avatar} id=${device.avatar} color=${device.color} name=${device.name} size="44" />
        <b class="ellipsis">${device.name}</b>
        <span class="join-code num" aria-label=${t('Código', 'Code')}>${device.code}</span>
        <${Button} size="small" onClick=${() => attempt(() => remove(`/api/admin/devices/${device.id}`))}>${t('Rechazar', 'Decline')}<//>
        <${Button} size="small" kind="primary" onClick=${() => accept(device.id)}>${t('Aceptar', 'Accept')}<//>
      </li>`,
    )}</ul>
  </section>`;
}

function Live({ hub, list }) {
  return html`<section>
    <h2>${t('Ahora mismo', 'Right now')}</h2>
    <ul class="live">${list.map(r => {
      const from = person(hub, r.from), to = person(hub, r.to), progress = r.bytes ? r.transferred / r.bytes : 0;
      const left = r.speed > 1000 ? duration((r.bytes - r.transferred) / r.speed) : null;
      return html`<li key=${r.session}>
        <${Avatar} ...${from} size="44" />
        <div class="grow">
          <p class="live-line"><b class="ellipsis">${from.name} ${t('a', 'to')} ${to.name}</b><span class="soft ellipsis">${some(r.names, 1)}</span></p>
          <${Cord} progress=${progress} files=${r.files} state=${r.stopped ? 'pause' : r.transferred ? 'run' : 'wait'} label=${`${from.name}, ${to.name}`} />
          <p class="soft num">${bytes(r.transferred)} ${t('de', 'of')} ${bytes(r.bytes)}${r.speed > 1000 ? `, ${speed(r.speed)}` : ''}${left ? t(`, faltan ${left}`, `, ${left} left`) : ''}</p>
        </div>
        <${Avatar} ...${to} size="44" />
        <${Button} size="small" icon="stop" disabled=${r.stopped} aria-label=${t('Detener este envío', 'Stop this transfer')}
          onClick=${() => attempt(() => post(`/api/admin/activity/${r.session}/stop`))}><span class="wide-only">${t('Detener', 'Stop')}</span><//>
      </li>`;
    })}</ul>
  </section>`;
}

function Welcome({ hub }) {
  return html`<section class="welcome">
    <${Chasqui} state="searching" size="168" />
    <div>
      <h1>${t(`${hub.name} está listo`, `${hub.name} is ready`)}</h1>
      <ol>
        <li>${t('Abre Al Toque en otro equipo de esta red.', 'Open Al Toque on another computer on this network.')}</li>
        <li>${t(`Toca ${hub.name} y pide unirte.`, `Tap ${hub.name} and ask to join.`)}</li>
        <li>${t('Aquí aparecerá su solicitud, con un código para comprobar que es quien dice ser.', 'The request will show up here, with a code to check who it is.')}</li>
      </ol>
      ${hub.code &&
      html`<p class="soft">${t('¿No aparece en la app? Escribe este código:', "Can't see it in the app? Type this code:")}${' '}
        <button type="button" class="copyable num" onClick=${() => copyText(hub.code)}>${hub.code}</button></p>`}
    </div>
  </section>`;
}

export function Home({ hub }) {
  const day = today.use(), joined = members(hub);
  useTick(60_000);
  if (!day) return null;
  const records = [...day.items, ...day.live].sort((a, b) => a.started.localeCompare(b.started));
  const total = day.total + day.live.length, moved = day.bytes + day.live.reduce((sum, r) => sum + r.transferred, 0);
  const people = new Set(records.flatMap(r => [r.from.id, r.to.id]).filter(Boolean)).size;
  const online = joined.filter(d => d.online);
  return html`
    <${Requests} hub=${hub} />
    ${joined.length || total
      ? html`<section class="day">
          <h1>${total ? t(`Hoy ${total === 1 ? 'pasó' : 'pasaron'} ${envios(total)} por tu red`, `${envios(total)} went through your network today`) : t('Hoy todavía no se ha enviado nada', 'Nothing has been sent today')}</h1>
          <p class="soft">${total ? `${bytes(moved)}${people > 1 ? t(` entre ${count(people)} equipos`, ` between ${count(people)} devices`) : ''}` : t('Cada envío aparecerá aquí como un nudo en el cordel del día.', "Each transfer will show up here as a knot on the day's cord.")}</p>
          <${Quipu} records=${records} />
          <${Legend} records=${records} />
        </section>`
      : !waiting(hub).length && html`<${Welcome} hub=${hub} />`}
    ${day.live.length > 0 && html`<${Live} hub=${hub} list=${day.live} />`}
    <section>
      <div class="section-head"><h2 class="grow">${t('Almacenes', 'Libraries')}</h2>
        ${hub.stores.length > 0 && html`<${Button} size="small" icon="plus" onClick=${() => void createStore()}>${t('Nuevo', 'New')}<//>`}</div>
      <${StoreTiles} hub=${hub} />
    </section>
    ${joined.length > 0 &&
    html`<section>
      <h2>${t('Equipos', 'Devices')}</h2>
      <p class="soft">${online.length === joined.length ? plural(joined.length, t('conectado', 'connected'), t('conectados', 'connected')) : t(`${count(online.length)} de ${count(joined.length)} conectados`, `${count(online.length)} of ${count(joined.length)} connected`)}</p>
      <ul class="faces">${[...joined].sort((a, b) => b.online - a.online || nameOf(a).localeCompare(nameOf(b))).slice(0, 40).map(
        device => html`<li key=${device.id}><button type="button" onClick=${() => go('equipos', device.id)}>
          <${Avatar} id=${device.avatar} color=${device.color} name=${device.name} size="52" asleep=${!device.online} />
          <span class="ellipsis">${nameOf(device)}</span></button></li>`,
      )}</ul>
    </section>`}`;
}
