// El inicio: cada persona es su propio botón. Se toca para hablarle; se le sueltan archivos encima para enviárselos.

import { cls, html, memo, t, useEffect, useRef, useState } from '/comun/core.js';
import { Chasqui } from '/comun/chasqui.js';
import { reason } from '/comun/errors.js';
import { ago, bytes, capital, count, files, some } from '/comun/format.js';
import { Icon } from '/comun/icons.js';
import { Button, ask, openMenu } from '/comun/widgets.js';
import { call, hubs, me, people, pending, recent, tell, transfers } from './bridge.js';
import { Connect, connectWith, openFirewall } from './connect.js';
import { change, choose, forget, pinChat, rename } from './contact.js';
import { over } from './drop.js';
import { phone } from './host.js';
import { GroupSheet, makeGroup } from './groups.js';
import { StoreList } from './libraries.js';
import { Notice } from './notice.js';
import { go } from './route.js';
import { Moving, isGood } from './transfers.js';
import { Face, companions, find, isOnline, nearby } from './who.js';

// ── Personas ────────────────────────────────────────────────────────────────────

const Person = memo(({ person, picked, picking, moving, cheer, target, onOpen, onPick }) => {
  const online = isOnline(person), { deviceId: id, name, unread, last } = person;
  const says = [name, !online && t('sin conexión', 'offline'), unread > 0 && t(`${unread} sin leer`, `${unread} unread`)].filter(Boolean).join(', ');
  const menu = event => {
    event.preventDefault();
    openMenu(event, [
      { icon: 'send', text: t('Enviar archivos', 'Send files'), run: () => choose('files', [id]) },
      phone
        ? { icon: 'image', text: t('Enviar fotos', 'Send photos'), run: () => choose('photos', [id]) }
        : { icon: 'folder', text: t('Enviar una carpeta', 'Send a folder'), run: () => choose('folders', [id]) },
      { icon: 'check', text: t('Elegir varios', 'Select several'), run: () => onPick(id) },
      !phone && { icon: 'pin', text: t('Fijar el chat en la pantalla', 'Pin the chat to the screen'), run: () => pinChat(id) },
      { icon: 'star', text: person.favorite ? t('Que deje de ir primero', 'Stop keeping first') : t('Poner siempre primero', 'Always keep first'), run: () => change(person, { favorite: !person.favorite }) },
      { icon: 'pencil', text: t('Cambiar cómo le llamas', 'Change what you call them'), run: () => rename(person) },
      { icon: 'link', text: t('Volver a conectar', 'Connect again'), run: () => connectWith(person) },
      { icon: 'trash', text: t('Quitar', 'Remove'), danger: true, run: () => forget(person) },
    ]);
  };
  return html`<li class=${cls('person', picked && 'picked')} data-drop=${id}>
    <button type="button" class="person-main" aria-label=${says} title=${unread && last?.text ? `${name}: ${last.text}` : name}
      onClick=${e => (e.ctrlKey || e.metaKey ? onPick(id) : onOpen(id))} onContextMenu=${menu}>
      <${Face} person=${person} size="64" asleep=${!online && !moving} target=${target} mood=${moving ? 'focused' : 'idle'} cheer=${cheer} />
      ${unread > 0 && html`<b class="count num">${unread > 99 ? '99+' : unread}</b>`}
      <span class="person-name">${name}</span>
    </button>
    ${picking && html`<button type="button" class="pick" role="checkbox" aria-checked=${picked} aria-label=${t(`Elegir a ${name}`, `Select ${name}`)}
      onClick=${() => onPick(id)}><${Icon} name="check" size="14" stroke="3" /></button>`}
  </li>`;
});

function Group({ group, members, target, onOpen }) {
  return html`<li class=${cls('person', target && 'target')} data-drop=${members.map(m => m.deviceId).join(' ')}>
    <button type="button" class="person-main" title=${some(members.map(m => m.name), 4)} onClick=${onOpen}>
      <span class="cluster">${members.length
        ? members.slice(0, 4).map(m => html`<${Face} key=${m.deviceId} person=${m} size=${members.length > 1 ? 27 : 40} asleep=${!isOnline(m)} />`)
        : html`<${Icon} name="users" size="26" />`}</span>
      <span class="person-name">${group.name}</span>
    </button>
  </li>`;
}

/** `onCode`: para llegar a quien no está en esta lista. */
function Near({ list, sending, onCode }) {
  if (!list.length) return null;
  return html`<section class="block">
    <div class="block-head"><h2>${t('Cerca de ti', 'Nearby')}</h2>
      ${onCode && html`<${Button} icon="hash" kind="quiet" size="small" onClick=${onCode}>${t('Con un código', 'With a code')}<//>`}</div>
    <ul>${list.map(
      person => html`<li key=${person.deviceId} class="near">
        <${Face} person=${person} size="34" />
        <b class="grow ellipsis">${person.name}</b>
        <${Button} size="small" onClick=${() => void connectWith(person)}>${sending ? t('Conectar y enviar', 'Connect and send') : t('Conectar', 'Connect')}<//>
      </li>`,
    )}</ul>
  </section>`;
}

/** Con la app abierta en el otro equipo, a estas alturas ya habría aparecido. */
const LATE = 30_000;

/** Todavía no hay compañeros. */
function Nobody({ near, onConnect }) {
  const [late, setLate] = useState(false), walled = me.use().platform === 'windows' && late;
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), LATE);
    return () => clearTimeout(timer);
  }, []);
  return html`<section class="nobody">
    <${Chasqui} state=${near.length ? 'attentive' : 'searching'} size="132" />
    ${near.length
      ? html`<h2>${t('Hay alguien cerca', "There's someone nearby")}</h2>
          <p class="soft">${t('Conéctense una vez y ya podrán enviarse cosas cuando quieran.', 'Connect once and you can send things to each other whenever you like.')}</p>`
      : html`<h2>${t('Buscando en tu red', 'Looking around your network')}</h2>
          <p class="soft">${t('Abre Al Toque en el otro equipo y aparecerá aquí.', "Open Al Toque on the other device and it'll show up here.")}</p>
          ${walled && html`<p class="soft">${t('¿Ya está abierto? Puede que el firewall de los dos lo bloquee. Basta con permitirlo en uno.', 'Already open? The firewall on both devices may be blocking it. Allowing it on one is enough.')}</p>`}
          <${Button} icon="hash" onClick=${onConnect}>${t('Conectar con un código', 'Connect with a code')}<//>
          ${walled && html`<${Button} icon="shield" onClick=${openFirewall}>${t('Permitir en este equipo', 'Allow on this device')}<//>`}`}
  </section>`;
}

function People({ waiting, picked, setPicked, onSend, onConnect }) {
  const { list, groups } = people.use(), hovering = over.use(), running = transfers.use();
  const team = companions(list), near = nearby(list), choosing = !!waiting || picked.length > 0;
  const pick = id => setPicked(now => (now.includes(id) ? now.filter(one => one !== id) : [...now, id]));
  // Las fichas no se redibujan porque cambie lo que hace un toque: preguntan aquí.
  const act = useRef({});
  act.current = { pick, open: id => (picked.length ? pick(id) : waiting ? onSend([id]) : go('chat', id)) };
  const [open, choosePerson] = useState(() => [id => act.current.open(id), id => act.current.pick(id)])[0];
  const openGroup = (group, members) => {
    if (waiting && members.length) onSend(members.map(m => m.deviceId));
    else ask(close => html`<${GroupSheet} group=${group} close=${close} onSend=${ids => choose('files', ids)} />`);
  };
  if (!team.length) {
    const byCode = () => void onConnect();
    return html`<${Nobody} near=${near} onConnect=${byCode} /><${Near} list=${near} sending=${!!waiting} onCode=${byCode} />`;
  }
  return html`
    ${waiting && html`<h2 class="to-whom">${picked.length ? t('¿Alguien más?', 'Anyone else?') : t('¿Para quién?', 'Who is it for?')}</h2>`}
    <ul class=${cls('people', choosing && 'choosing')}>
      ${team.map(person => {
        const theirs = running.filter(one => one.peerId === person.deviceId), id = person.deviceId;
        return html`<${Person} key=${id} person=${person} picked=${picked.includes(id)} picking=${choosing} moving=${theirs.some(one => !one.finished)}
          cheer=${theirs.filter(one => isGood(one.state)).length} target=${hovering === id} onOpen=${open} onPick=${choosePerson} />`;
      })}
      ${groups.filter(group => !group.archived).map(group => {
        const members = team.filter(person => group.members.includes(person.deviceId));
        return html`<${Group} key=${group.id} group=${group} members=${members} target=${hovering && hovering === members.map(m => m.deviceId).join(' ')}
          onOpen=${() => openGroup(group, members)} />`;
      })}
      ${!choosing && html`<li class="person"><button type="button" class="person-main" onClick=${() => void onConnect()}>
        <span class="add-tile"><${Icon} name="plus" size="26" /></span><span class="person-name">${t('Conectar', 'Connect')}</span></button></li>`}
    </ul>
    <${Near} list=${near} sending=${!!waiting} />
    ${!choosing && html`<${Latest} />`}`;
}

// ── Lo último ───────────────────────────────────────────────────────────────────

const trouble = result =>
  ({
    failed: t('no llegó', "didn't arrive"),
    partial: t('llegó solo una parte', 'only part arrived'),
    declined: t('no se aceptó', 'declined'),
    cancelled: t('cancelado', 'cancelled'),
  })[result];

export function RecentRow({ entry }) {
  const { id, mine, peerName, names, oneFolder, fileCount, totalBytes, result, error, errorDetail, time, canRetry, canOpen } = entry;
  const title = fileCount > 1 && names[0] && !oneFolder ? t(`${names[0]} y ${count(fileCount - 1)} más`, `${names[0]} and ${count(fileCount - 1)} more`) : names[0] || files(fileCount);
  const wrong = trouble(result), why = error && (result === 'failed' || result === 'partial' || error === 'E_STOPPED') && reason(error, errorDetail, find(entry.peerId)?.os);
  return html`<li class="recent">
    <${Face} person=${{ ...entry, name: peerName }} size="34" />
    <div class="recent-text">
      <span class="ellipsis" title=${names.join('\n')}>${title}</span>
      <span class="hint">${mine ? t(`Para ${peerName}`, `To ${peerName}`) : t(`De ${peerName}`, `From ${peerName}`)}, ${oneFolder && `${files(fileCount)}, `}${wrong ? html`<em>${wrong}</em>` : bytes(totalBytes)}, ${ago(time)}</span>
      ${why && html`<span class="hint">${capital(why)}</span>`}
    </div>
    ${canOpen && html`<${Button} icon="folder" kind="quiet" size="small" aria-label=${t('Ver en la carpeta', 'Show in folder')} title=${t('Ver en la carpeta', 'Show in folder')}
      onClick=${() => tell('reveal_recent', { id })} />`}
    ${canRetry && (wrong
      ? html`<${Button} icon="retry" size="small" onClick=${() => tell('retry_recent', { id })}>${t('Reintentar', 'Try again')}<//>`
      : html`<${Button} icon="retry" kind="quiet" size="small" aria-label=${t('Volver a enviar', 'Send again')} title=${t('Volver a enviar', 'Send again')} onClick=${() => tell('retry_recent', { id })} />`)}
  </li>`;
}

function Latest() {
  const list = recent.use();
  if (!list.length) return null;
  return html`<section class="block">
    <div class="block-head"><h2>${t('Lo último', 'Latest')}</h2>
      ${list.length > 3 && html`<${Button} kind="quiet" size="small" onClick=${() => go('historial')}>${t('Ver todo', 'See all')}<//>`}</div>
    <ul>${list.slice(0, 3).map(entry => html`<${RecentRow} key=${entry.id} entry=${entry} />`)}</ul>
  </section>`;
}

// ── El pie: siempre el siguiente paso ───────────────────────────────────────────

const names = ids => ids.map(id => find(id)?.name ?? '');

/** Hay algo elegido (archivos, o un texto que comparte otra app) y falta decir para quién. */
function PendingBar({ waiting, picked, message, setMessage, onSend }) {
  const { text, names: shown, items, files: amount, bytes: size } = waiting, rest = items - shown.length;
  return html`<footer class="bottom pending">
    <div class="pending-head">
      <${Icon} name=${text ? 'message' : 'paperclip'} />
      ${text
        ? html`<p class="grow ellipsis" title=${text}>${text}</p>`
        : html`<p class="grow ellipsis" title=${shown.join('\n')}>${amount != null && html`<b class="num">${files(amount)}, ${bytes(size)}: </b>`}
            <span class="soft">${shown.join(', ')}${rest > 0 && t(` y ${count(rest)} más`, ` and ${count(rest)} more`)}</span></p>`}
      <${Button} icon="close" kind="quiet" size="small" aria-label=${t('No enviar', "Don't send")} onClick=${() => call('set_pending', { paths: [] })} />
    </div>
    ${!text && html`<input type="text" value=${message} maxlength="500" aria-label=${t('Mensaje', 'Message')} placeholder=${t('Añade un mensaje, si quieres', 'Add a message, if you like')}
      onInput=${e => setMessage(e.currentTarget.value)} />`}
    ${picked.length > 0 && html`<${Button} kind="primary" icon="send" onClick=${() => onSend(picked)}>${t(`Enviar a ${some(names(picked))}`, `Send to ${some(names(picked))}`)}<//>`}
  </footer>`;
}

function Bottom({ waiting, picked, setPicked, ...rest }) {
  const hovering = over.use();
  if (hovering !== null) {
    return html`<footer class="bottom"><p class=${cls('drop-later', hovering === '' && 'here')}>
      ${t('Suéltalos sobre alguien, o aquí para elegir después', 'Drop them on someone, or here to choose later')}</p></footer>`;
  }
  if (waiting) return html`<${PendingBar} waiting=${waiting} picked=${picked} ...${rest} />`;
  if (picked.length) {
    return html`<footer class="bottom">
      ${picked.length > 1 && html`<${Button} icon="users" onClick=${async () => (await makeGroup(picked)) && setPicked([])}>${t('Hacer grupo', 'Make group')}<//>`}
      <${Button} class="grow" kind="primary" icon="send" onClick=${async () => (await choose('files', picked)) && setPicked([])}>${t(`Enviar a ${some(names(picked), 1)}`, `Send to ${some(names(picked), 1)}`)}<//>
    </footer>`;
  }
  return html`<footer class="bottom">
    <${Button} class="grow" kind="primary" icon="send" onClick=${() => choose('files')}>${t('Enviar archivos', 'Send files')}<//>
    ${phone
      ? html`<${Button} icon="image" onClick=${() => choose('photos')}>${t('Fotos', 'Photos')}<//>`
      : html`<${Button} icon="folder" aria-label=${t('Enviar una carpeta', 'Send a folder')} title=${t('Enviar una carpeta', 'Send a folder')} onClick=${() => choose('folders')} />`}
  </footer>`;
}

const TABS = () => [['', t('Personas', 'People')], ['almacenes', t('Almacenes', 'Libraries')]];

/** `asked`: lo que pidió la bandeja o la línea de comandos al abrir el panel. */
export function Home({ tab, asked }) {
  const mine = me.use(), waiting = pending.use(), servers = hubs.use();
  const [chosen, setPicked] = useState([]), [message, setMessage] = useState(''), [connecting, setConnecting] = useState(false);
  people.use();
  // Quien se quitó de los compañeros ya no está elegido.
  const picked = chosen.filter(id => find(id)?.trusted);
  useEffect(() => {
    if (asked !== 'conectar' && asked !== 'elegir') return;
    if (asked === 'conectar') setConnecting(true);
    else choose('files');
    go('');
  }, [asked]);
  // Lo que comparte otra app puede venir para alguien: se propone, y se confirma con un toque.
  useEffect(() => void (waiting?.to && setPicked([waiting.to])), [waiting?.to]);
  const send = to => {
    setPicked([]);
    setMessage('');
    return tell('send', { to, message: message.trim() || undefined });
  };
  useEffect(() => {
    if (!waiting && !picked.length) return undefined;
    const back = event => {
      if (event.key !== 'Escape' || document.querySelector('dialog[open], .menu')) return;
      event.preventDefault();
      setPicked([]);
      call('set_pending', { paths: [] });
    };
    addEventListener('keydown', back, true);
    return () => removeEventListener('keydown', back, true);
  }, [!!waiting, picked.length]);
  const shared = { waiting, picked, setPicked, onSend: send };
  return html`
    <${Notice} mine=${mine} />
    ${servers.length > 0 && !waiting && html`<nav class="tabs">${TABS().map(
      ([key, text]) => html`<button type="button" key=${key} aria-current=${key === tab ? 'page' : undefined} onClick=${() => go(key)}>${text}</button>`,
    )}</nav>`}
    <main class="scroll">
      ${tab && !waiting ? html`<${StoreList} />` : html`<${People} ...${shared} onConnect=${() => setConnecting(true)} />`}
    </main>
    <${Moving} />
    ${(!tab || waiting) && html`<${Bottom} ...${shared} message=${message} setMessage=${setMessage} />`}
    ${connecting && html`<${Connect} onClose=${() => setConnecting(false)} />`}`;
}
