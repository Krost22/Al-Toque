// Una conversación: mensajes y archivos con alguien, en orden. La usan el panel y los chats fijados en la pantalla.

import { cls, html, memo, t, useEffect, useLayoutEffect, useRef, useState } from '/comun/core.js';
import { Cord } from '/comun/cord.js';
import { ago, bytes, capital, clock, count, dayName, files } from '/comun/format.js';
import { Icon } from '/comun/icons.js';
import { kindIcon } from '/comun/kinds.js';
import { Button, confirm, openMenu } from '/comun/widgets.js';
import { call, dragWindow, me, onEvent, people, tell, transfers } from './bridge.js';
import { connectWith } from './connect.js';
import { change, choose, forget, pinChat, rename } from './contact.js';
import { over } from './drop.js';
import { phone } from './host.js';
import { Hide } from './header.js';
import { go } from './route.js';
import { cancel, pace, status } from './transfers.js';
import { Face, isOnline, openCarefully, useWatch } from './who.js';

const PAGE = 60;
// Sin los caracteres invisibles que cambian la dirección del texto: harían ver una dirección que no es.
const LINK = /\bhttps?:\/\/[^\s<>"\p{Cf}]+[^\s<>"\p{Cf}.,;:!?)\]}'»]/giu;

/** El texto con sus enlaces, que se abren en el navegador. */
function Words({ text }) {
  const parts = [];
  let from = 0;
  for (const { 0: url, index } of text.matchAll(LINK)) {
    parts.push(text.slice(from, index), html`<a href=${url} onClick=${e => (e.preventDefault(), tell('open_link', { url: e.currentTarget.href }))}>${url}</a>`);
    from = index + url.length;
  }
  return html`<p class="words">${parts}${text.slice(from)}</p>`;
}

const RESULT = () => ({
  failed: t('No llegó', "Didn't arrive"),
  partial: t('Llegó solo una parte', 'Only part arrived'),
  declined: t('No se aceptó', 'Declined'),
  cancelled: t('Cancelado', 'Cancelled'),
});

/** En el escritorio las fotos se ven en su propia ventana; en el teléfono, encima del panel. */
const viewPhoto = (peer, message, index) => (phone ? go('foto', peer, message, index) : call('view_photo', { peer, path: `${message}/${index}` }));

/** Fotos: se ven ahí mismo, hasta cuatro, y las demás se cuentan. */
function Photos({ peer, message }) {
  const [lost, setLost] = useState([]), { names, id } = message;
  const shown = names.map((file, index) => ({ ...file, index })).filter(file => file.seen && !lost.includes(file.index));
  if (!shown.length) return null;
  const rest = names.length - 4;
  return html`<div class=${cls('photos', `n${Math.min(4, shown.length)}`)}>
    ${shown.slice(0, 4).map(
      ({ name, index }, at) => html`<button type="button" key=${index} aria-label=${t(`Ver ${name}`, `View ${name}`)} onClick=${() => viewPhoto(peer, id, index)}>
        <img src=${`/photo/${peer}/${id}/${index}?thumb`} alt="" loading="lazy" decoding="async" onError=${() => setLost(now => [...now, index])} />
        ${at === 3 && rest > 0 && html`<b class="num">+${count(rest)}</b>`}</button>`,
    )}
  </div>`;
}

function Files({ peer, message, running }) {
  const { id, mine, names, fileCount, totalBytes, result } = message;
  const pictures = names.length > 0 && names.length === fileCount && fileCount <= 20 && names.every(f => f.kind === 'image') && (!result || result === 'ok');
  const open = (index, folder) => openCarefully(sure => call('open_chat_file', { peer, message: id, index, folder, sure }), names[index].name);
  // Con carpetas, lo que no cabe se cuenta por cosas enviadas; cuántos archivos eran se dice abajo.
  const folders = names.some(f => f.kind === 'folder'), rest = (folders ? names.length : fileCount) - Math.min(3, names.length);
  const wrong = RESULT()[result], first = names.findIndex(file => file.here);
  return html`
    ${pictures && html`<${Photos} peer=${peer} message=${message} />`}
    ${(!pictures || !names.some(file => file.seen)) && html`<ul class="attached">
      ${names.slice(0, 3).map(({ name, kind, here }, index) => html`<li key=${index}><button type="button" class="attachment" disabled=${!here} title=${name} onClick=${() => open(index, false)}>
        <span class=${`kind-tile k-${kind}`}><${Icon} name=${kindIcon(kind)} size="20" /></span><span class="ellipsis">${name}</span></button></li>`)}
      ${rest > 0 && html`<li class="hint">${names.length ? t(`y ${count(rest)} más`, `and ${count(rest)} more`) : files(fileCount)}</li>`}
    </ul>`}
    ${running
      ? html`<div class="attached-run"><${Cord} progress=${running.fraction} files=${fileCount} label=${names[0]?.name}
            state=${running.state === 'transferring' ? 'run' : running.state === 'reconnecting' ? 'pause' : 'wait'} />
          <span class="hint grow num">${pace(running).join(', ') || status(running)}</span>
          <${Button} icon="close" kind="quiet" size="small" aria-label=${t('Cancelar', 'Cancel')} onClick=${() => cancel(running)} /></div>`
      : html`<p class="attached-foot hint"><span class=${cls('grow', wrong && 'wrong')}>${wrong ?? (folders ? `${files(fileCount)}, ${bytes(totalBytes)}` : bytes(totalBytes))}</span>
          ${first >= 0 && html`<${Button} icon="folder" kind="quiet" size="small" aria-label=${t('Mostrar en la carpeta', 'Show in folder')} title=${t('Mostrar en la carpeta', 'Show in folder')}
            onClick=${() => open(first, true)} />`}</p>`}`;
}

const Bubble = memo(({ peer, message, running, follows }) => html`<li class=${cls('bubble', message.mine && 'mine', message.files && 'files', follows && 'follows')} title=${capital(ago(message.time))}>
  ${message.text && html`<${Words} text=${message.text} />`}
  ${message.files && html`<${Files} peer=${peer} message=${message} running=${running} />`}
</li>`);

/** Los mensajes seguidos de la misma persona van juntos; al cambiar de día se dice cuál es. */
function Thread({ peer, person, list }) {
  const running = transfers.use(), rows = [];
  let day = '', last = null;
  for (const message of list) {
    const today = dayName(message.time), near = last && last.mine === message.mine && today === day && new Date(message.time) - new Date(last.time) < 300_000;
    if (today !== day) rows.push(html`<li key=${`d${today}`} class="day">${capital(today)}</li>`);
    else if (!near && last && new Date(message.time) - new Date(last.time) > 3_600_000) rows.push(html`<li key=${`h${message.id}`} class="day">${clock(message.time)}</li>`);
    rows.push(html`<${Bubble} key=${message.id} peer=${peer} message=${message} follows=${near} running=${message.files && running.find(one => `t${one.id}` === message.id && !one.finished)} />`);
    day = today;
    last = message;
  }
  // Una sola marca, al final: de ahí para arriba está todo igual o mejor.
  const waits = list.some(m => m.mine && !m.files && !m.delivered);
  if (waits) rows.push(html`<li key="waits" class="delivery"><${Icon} name="clock" size="13" />${t(`Le llegará a ${person.name} cuando se conecte`, `${person.name} will get it when they connect`)}</li>`);
  else if (last?.mine && !last.files) rows.push(html`<li key="got" class="delivery"><${Icon} name="check" size="13" />${t('Entregado', 'Delivered')}</li>`);
  return html`<ol class="thread">${rows}</ol>`;
}

function Composer({ peer, person }) {
  const [text, setText] = useState(''), area = useRef();
  useLayoutEffect(() => {
    // Crece con lo escrito hasta unas cinco líneas.
    area.current.style.height = 'auto';
    area.current.style.height = `${Math.min(132, area.current.scrollHeight + 2)}px`;
  }, [text]);
  // En el teléfono abriría el teclado y taparía la conversación.
  useEffect(() => void (!phone && document.hasFocus() && area.current.focus()), []);
  const say = async () => {
    if (!text.trim()) return;
    setText('');
    if (!(await tell('say', { peer, text }))) setText(text);
  };
  const paste = event => {
    // El texto lo pega la página; los archivos y las imágenes los toma el programa, con su nombre y su ruta.
    if (!event.clipboardData.types.includes('Files')) return;
    event.preventDefault();
    tell('paste', { peer });
  };
  // Al enviar se sigue escribiendo: en el teléfono, perder el foco cerraría el teclado entre mensaje y mensaje.
  const keepFocus = event => event.preventDefault();
  return html`<form class="composer" onSubmit=${e => (e.preventDefault(), say())}>
    <${Button} icon="paperclip" kind="quiet" aria-label=${t('Enviar archivos', 'Send files')} title=${t('Enviar archivos', 'Send files')} onClick=${() => choose('files', [peer])} />
    <textarea ref=${area} rows="1" value=${text} maxlength="8000" aria-label=${t('Mensaje', 'Message')} placeholder=${t(`Escribe a ${person.name}`, `Write to ${person.name}`)}
      onInput=${e => setText(e.currentTarget.value)} onPaste=${paste}
      onKeyDown=${e => e.key === 'Enter' && !phone && !e.shiftKey && !e.isComposing && (e.preventDefault(), say())} />
    <${Button} icon="send" kind=${text.trim() ? 'primary' : 'quiet'} type="submit" disabled=${!text.trim()} aria-label=${t('Enviar', 'Send')} onMouseDown=${keepFocus} />
  </form>`;
}

function menu(event, person, { pinned, onGone }) {
  const { deviceId: peer, name, favorite, autoAccept } = person;
  openMenu(event.currentTarget, [
    phone
      ? { icon: 'image', text: t('Enviar fotos', 'Send photos'), run: () => choose('photos', [peer]) }
      : { icon: 'folder', text: t('Enviar una carpeta', 'Send a folder'), run: () => choose('folders', [peer]) },
    !pinned && !phone && { icon: 'pin', text: t('Fijar en la pantalla', 'Pin to the screen'), run: () => pinChat(peer).then(onGone) },
    { icon: 'star', text: favorite ? t('Quitar de favoritos', 'Stop keeping first') : t('Añadir a favoritos', 'Always keep first'), run: () => change(person, { favorite: !favorite }) },
    { icon: 'shieldCheck', text: t('Recibir sin preguntar', 'Receive without asking'), checked: autoAccept, run: () => change(person, { autoAccept: !autoAccept }) },
    { icon: 'pencil', text: t('Cambiar nombre', 'Change what you call them'), run: () => rename(person) },
    !pinned && { icon: 'link', text: t('Volver a conectar', 'Connect again'), run: () => connectWith(person) },
    {
      icon: 'trash', text: t('Borrar la conversación', 'Delete the conversation'), danger: true,
      run: async () => {
        const sure = await confirm({ title: t(`¿Borrar la conversación con ${name}?`, `Delete the conversation with ${name}?`), text: t('Se borra solo en este equipo. Los archivos recibidos se quedan en su carpeta.', 'It is deleted only on this device. Received files stay in their folder.'), action: t('Borrar', 'Delete') });
        if (sure) tell('clear_chat', { peer });
      },
    },
    { icon: 'ban', text: t(`Quitar a ${name}`, `Remove ${name}`), danger: true, run: async () => (await forget(person)) && onGone() },
  ]);
}

/** `pinned`: es una ventanita aparte, que se encoge con `onCollapse`. `onBack` cierra. */
export function Conversation({ peer, onBack, pinned, collapsed, onCollapse }) {
  const person = people.use().list.find(p => p.deviceId === peer), mine = me.use();
  const [page, setPage] = useState(null), box = useRef(), bottom = useRef(true), height = useRef(0), asked = useRef(PAGE);
  useWatch(collapsed ? null : peer);
  const load = async most => {
    asked.current = most;
    const next = await call('messages', { peer, before: null, most });
    if (asked.current === most) setPage(next);
  };
  useEffect(() => {
    load(PAGE);
    return onEvent('chat', who => who === peer && load(Math.max(PAGE, asked.current)));
  }, [peer]);
  // Quien está abajo sigue viendo lo último; quien subió a leer se queda donde estaba.
  useLayoutEffect(() => {
    const element = box.current;
    if (!element || !page) return;
    element.scrollTop = bottom.current ? element.scrollHeight : element.scrollTop + element.scrollHeight - height.current;
    height.current = element.scrollHeight;
  }, [page]);
  // También al girar el teléfono, cuando sale el teclado o si se estira la ventana.
  useEffect(() => {
    const element = box.current;
    if (!element) return;
    const sizes = new ResizeObserver(() => {
      if (bottom.current) element.scrollTop = element.scrollHeight;
    });
    sizes.observe(element);
    return () => sizes.disconnect();
  }, [collapsed, !person?.trusted]);
  const scroll = event => {
    const { scrollTop, scrollHeight, clientHeight } = event.currentTarget;
    bottom.current = scrollHeight - scrollTop - clientHeight < 40;
    height.current = scrollHeight;
    if (scrollTop < 80 && page?.more && asked.current === page.messages.length) load(asked.current + PAGE);
  };
  useEffect(() => {
    if (!person?.trusted) onBack();
  }, [person?.trusted]);
  if (!person?.trusted) return null;
  const online = isOnline(person), dropping = over.use() !== null;
  return html`
    <header class=${cls('top', 'page-top', 'chat-top')} onMouseDown=${e => dragWindow(e, onCollapse)}>
      ${!pinned && html`<${Button} icon="chevronLeft" kind="quiet" aria-label=${t('Volver', 'Back')} onClick=${() => void onBack()} />`}
      <${Face} person=${person} size=${pinned ? 32 : 38} asleep=${!online} />
      <div class="grow chat-who"><b class="ellipsis">${person.name}</b>
        ${!pinned && html`<span class="hint ellipsis">${online ? t('En línea', 'Online') : t('Sin conexión', 'Offline')}</span>`}</div>
      ${pinned && person.unread > 0 && html`<b class="count inline num">${person.unread}</b>`}
      ${!collapsed && html`<${Button} icon="more" kind="quiet" aria-label=${t('Más opciones', 'More options')} onClick=${e => menu(e, person, { pinned, onGone: onBack })} />`}
      ${pinned
        ? html`<${Button} icon=${collapsed ? 'chevronDown' : 'minus'} kind="quiet" aria-label=${collapsed ? t('Abrir', 'Open') : t('Minimizar', 'Collapse')} onClick=${() => void onCollapse()} />
            <${Button} icon="close" kind="quiet" aria-label=${t('Quitar de la pantalla', 'Remove from the screen')} onClick=${() => void onBack()} />`
        : html`<${Hide} />`}
    </header>
    ${!collapsed && html`
      <main class=${cls('scroll', 'chat', dropping && 'dropping')} ref=${box} onScroll=${scroll} data-drop=${peer}>
        ${page && (page.messages.length
          ? html`<${Thread} peer=${peer} person=${person} list=${page.messages} mine=${mine} />`
          : html`<div class="empty tall"><${Face} person=${person} size="88" asleep=${!online} /><p>${phone ? t(`Escríbele a ${person.name} o mándale archivos con el clip.`, `Write to ${person.name} or send files with the clip.`) : t(`Escríbele a ${person.name} o suelta archivos aquí.`, `Write to ${person.name} or drop files here.`)}</p></div>`)}
        ${dropping && html`<p class="drop-here">${t(`Suéltalos para enviárselos a ${person.name}`, `Drop them to send them to ${person.name}`)}</p>`}
      </main>
      <${Composer} peer=${peer} person=${person} />`}`;
}
