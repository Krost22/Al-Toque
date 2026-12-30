// Las tarjetas: lo que pide una respuesta, o acaba de pasar mientras haces otra cosa. Se van solas, salvo que el ratón esté
// encima o que haya que decidir algo. En el escritorio salen en la esquina de la pantalla; en el teléfono, sobre el panel.

import { cls, createPortal, html, t, useEffect, useEvent, useState, useTick } from '/comun/core.js';
import { bytes, count, duration, files } from '/comun/format.js';
import { Icon } from '/comun/icons.js';
import { kindIcon } from '/comun/kinds.js';
import { Button, Check, Path, Safe, openMenu } from '/comun/widgets.js';
import { call, corner, me, offers, pairing, people, tell, transfers } from './bridge.js';
import { Compare } from './connect.js';
import { phone } from './host.js';
import { AnyRow, isBad, isGood } from './transfers.js';
import { Face, companions, find, isOnline } from './who.js';

const dismiss = key => call('dismiss', { key });

/** Quita la tarjeta pasado un tiempo; mientras el ratón está encima, no cuenta. */
function useLeave(key, ms, hovering) {
  useEffect(() => {
    if (!ms || hovering) return undefined;
    const timer = setTimeout(() => dismiss(key), ms);
    return () => clearTimeout(timer);
  }, [key, ms, hovering]);
}

const Close = ({ id }) => html`<${Button} icon="close" kind="quiet" size="small" aria-label=${t('Cerrar', 'Close')} onClick=${() => dismiss(id)} />`;

// ── Te quieren enviar algo ──────────────────────────────────────────────────────

function OfferFile({ file, checked, onChange }) {
  const { name, size, kind, dangerous, misleading, exists } = file;
  const note = misleading
    ? t('El nombre puede ser engañoso: revisa la extensión.', 'The name is misleading: check how it ends.')
    : dangerous ? t('Es un programa. Márcalo solo si lo esperabas.', "It's a program. Check it only if you were expecting it.")
    : exists ? t('Ya lo tienes: se omite.', 'You already have it: it will be skipped.') : '';
  return html`<li class=${cls('offer-file', (dangerous || misleading) && 'risky')}><label>
    <${Check} checked=${checked && !exists} label=${name} onChange=${onChange} />
    <span class=${`kind-tile k-${kind}`}><${Icon} name=${kindIcon(kind)} size="17" /></span>
    <span class="grow offer-name"><span class="ellipsis" title=${name}>${name}</span>${note && html`<span class="hint">${note}</span>`}</span>
    <span class="hint num">${bytes(size)}</span></label></li>`;
}

function Offer({ id }) {
  const offer = offers.use().find(o => o.id === id);
  const [skip, setSkip] = useState(() => new Set(offer?.dangerousIds));
  useTick(1000);
  if (!offer) return null;
  const { name, trusted, fileCount, totalBytes, message, folder, deadline } = offer, left = Math.max(0, (new Date(deadline) - Date.now()) / 1000);
  const chosen = fileCount - new Set([...skip, ...offer.existingIds]).size, risky = offer.files.some(f => f.dangerous || f.misleading);
  // Poco y de alguien conocido: basta con decir qué es.
  const plain = trusted && fileCount === 1 && !risky, hidden = fileCount - offer.files.length;
  const toggle = file => on => setSkip(now => {
    const next = new Set(now);
    if (on) next.delete(file.id);
    else next.add(file.id);
    return next;
  });
  const answer = (accept, extra) => call('answer_offer', { id, answer: { accept, skip: accept ? [...skip] : [], ...extra } });
  return html`<article class="card">
    <header class="card-head"><${Face} person=${offer} size="44" mood="happy" />
      <div class="grow"><h2>${plain ? t(`${name} te quiere enviar ${offer.files[0].name}`, `${name} wants to send you ${offer.files[0].name}`) : t(`${name} te quiere enviar ${files(fileCount)}`, `${name} wants to send you ${files(fileCount)}`)}</h2>
        <p class="hint">${bytes(totalBytes)}${left < 60 ? t(`, quedan ${duration(left)} para responder`, `, ${duration(left)} left to answer`) : ''}</p></div></header>
    ${!trusted && html`<p class="unknown"><${Icon} name="shieldAlert" size="17" /><span>${t(`No es tu contacto: comprueba que de verdad es quien dice. Su código corto es ${offer.shortCode}.`, `Not one of your contacts: check it's really them. Their short code is ${offer.shortCode}.`)}</span></p>`}
    ${message && html`<blockquote>${message}</blockquote>`}
    ${!plain && html`<ul class="offer-files">${offer.files.map(file => html`<${OfferFile} key=${file.id} file=${file} checked=${!skip.has(file.id)} onChange=${toggle(file)} />`)}
      ${hidden > 0 && html`<li class="hint">${t(`y ${count(hidden)} más`, `and ${count(hidden)} more`)}</li>`}</ul>`}
    ${!phone && html`<p class="offer-folder hint"><${Icon} name="folder" size="15" /><${Path} path=${folder} />
      <button type="button" class="link" onClick=${() => tell('choose_offer_folder', { id })}>${t('Cambiar', 'Change')}</button></p>`}
    <footer class="card-actions">
      <${Button} icon="more" kind="quiet" aria-label=${t('Más opciones', 'More options')} onClick=${e => void openMenu(e.currentTarget, [
        trusted && { icon: 'shieldCheck', text: t(`Aceptar siempre lo de ${name}`, `Always accept from ${name}`), run: () => answer(true, { always: true }) },
        { icon: 'ban', text: t('Rechazar y bloquear', 'Decline and block'), danger: true, run: () => answer(false, { block: true }) },
      ])} />
      <span class="grow" />
      <${Button} onClick=${() => answer(false)}>${t('No', 'No')}<//>
      <${Button} kind="primary" disabled=${!chosen && !offer.existingIds.length} onClick=${() => answer(true)}>${chosen && chosen < fileCount
        ? t(`Recibir ${count(chosen)}`, `Receive ${count(chosen)}`)
        : chosen || !offer.existingIds.length ? t('Recibir', 'Receive') : t('De acuerdo', 'OK')}<//>
    </footer>
  </article>`;
}

// ── Alguien quiere conectarse ───────────────────────────────────────────────────

function Pair({ id, card, hovering }) {
  const prompt = pairing.use().prompts.find(p => p.peerId === id);
  useLeave(card.key, prompt ? 0 : 1, hovering);
  if (!prompt) return null;
  const { name, outcome, initiator } = prompt, done = outcome === 'paired';
  return html`<article class="card">
    <header class="card-head"><${Face} person=${prompt} size="44" mood=${done ? 'happy' : outcome ? 'sad' : 'idle'} cheer=${done ? 1 : 0} />
      <h2 class="grow">${done ? t(`Tú y ${name} ya están conectados`, `You and ${name} are connected`) : outcome ? t(`No te conectaste con ${name}`, `You didn't connect with ${name}`)
        : initiator ? t(`Conectar con ${name}`, `Connect with ${name}`) : t(`${name} quiere conectarse contigo`, `${name} wants to connect with you`)}</h2>
      ${outcome && html`<${Close} id=${card.key} />`}</header>
    ${!outcome && html`<div class="pairing small"><${Compare} prompt=${prompt} /></div>`}
  </article>`;
}

// ── Mensajes ────────────────────────────────────────────────────────────────────

function Message({ id, card, hovering }) {
  const person = find(id), [text, setText] = useState(''), [answering, setAnswering] = useState(false);
  useLeave(card.key, answering ? 0 : 8000, hovering);
  if (!person) return null;
  const reply = async event => {
    event.preventDefault();
    if (text.trim() && (await tell('say', { peer: id, text }))) dismiss(card.key);
  };
  const open = () => {
    dismiss(card.key);
    call('show_panel', { route: `/chat/${id}` });
  };
  return html`<article class="card">
    <header class="card-head"><${Face} person=${person} size="38" />
      <button type="button" class="grow said" onClick=${open}><b class="ellipsis">${person.name}</b>
        ${card.count > card.lines.length && html`<span class="hint">${t(`${count(card.count)} mensajes`, `${count(card.count)} messages`)}</span>`}
        ${card.lines.map((line, i) => html`<span key=${i} class="line">${line}</span>`)}</button>
      <${Close} id=${card.key} /></header>
    <form class="reply" onSubmit=${reply}><input value=${text} maxlength="8000" aria-label=${t('Responder', 'Reply')} placeholder=${t('Responder', 'Reply')} onFocus=${() => setAnswering(true)}
        onBlur=${() => setAnswering(!!text.trim())} onInput=${e => setText(e.currentTarget.value)} />
      ${text.trim() && html`<${Button} icon="send" kind="primary" type="submit" aria-label=${t('Enviar', 'Send')} />`}</form>
  </article>`;
}

// ── Envíos ──────────────────────────────────────────────────────────────────────

/** Cuánto se queda el resultado: lo recibido se suele abrir, así que espera más. */
function stay(group) {
  if (!group.length) return 1;
  if (group.some(one => !one.finished)) return 0;
  if (group.some(one => isBad(one.state))) return 12_000;
  return group.some(one => one.direction === 'receive' && isGood(one.state)) ? 20_000 : 4000;
}

/** `newer`: cuántas tarjetas hay más nuevas que esta. Lo que ya terminó no se amontona: las dos últimas, y las demás se van. */
function Transfer({ id, card, hovering, newer }) {
  const group = transfers.use().filter(one => (one.batch ?? one.id) === id), ms = stay(group);
  useLeave(card.key, ms && newer > 1 ? 1200 : ms, hovering);
  if (!group.length) return null;
  return html`<article class="card"><${AnyRow} group=${group} onHide=${() => dismiss(card.key)} /></article>`;
}

// ── Lo copiado ──────────────────────────────────────────────────────────────────

const copied = ({ what, preview, count: amount }) =>
  what === 'text' ? `«${preview}»` : what === 'picture' ? t('una imagen', 'an image') : amount === 1 ? preview : t(`${preview} y ${count(amount - 1)} más`, `${preview} and ${count(amount - 1)} more`);

const COPY_STAY = { offer: 7000, pick: 25_000, sent: 3000, empty: 4000 };

function Copy({ card, hovering }) {
  const { step, target, what } = card.copy, team = companions(people.use().list), who = target && find(target);
  useLeave(card.key, COPY_STAY[step], hovering);
  const send = peer => tell('send_copied', { peer });
  if (step === 'empty') return html`<article class="card"><p class="card-line"><${Icon} name="copy" /><span class="grow">${t('No hay nada copiado para enviar.', "There's nothing copied to send.")}</span><${Close} id=${card.key} /></p></article>`;
  if (step === 'sent') {
    return html`<article class="card"><p class="card-line"><${Icon} name="check" /><span class="grow ellipsis">${isOnline(who) ? t(`Enviado a ${who?.name}`, `Sent to ${who?.name}`) : t(`Le llegará a ${who?.name} cuando se conecte`, `${who?.name} will get it when they connect`)}</span></p></article>`;
  }
  if (step === 'offer') {
    return html`<article class="card"><p class="card-line"><${Icon} name=${what === 'picture' ? 'image' : what === 'files' ? 'file' : 'copy'} />
      <span class="grow ellipsis">${copied(card.copy)}</span>
      <${Button} size="small" kind="primary" onClick=${() => (who ? send(target) : call('pick_copied'))}>${who ? t(`Enviar a ${who.name}`, `Send to ${who.name}`) : t('Enviar', 'Send')}<//>
      <${Close} id=${card.key} /></p></article>`;
  }
  return html`<article class="card">
    <header class="card-head"><div class="grow"><h2>${t('¿A quién se lo envías?', 'Who do you send it to?')}</h2><p class="hint ellipsis">${copied(card.copy)}</p></div><${Close} id=${card.key} /></header>
    ${team.length
      ? html`<ul class="people compact">${team.slice(0, 8).map(person => html`<li key=${person.deviceId} class="person"><button type="button" class="person-main" title=${person.name} onClick=${() => send(person.deviceId)}>
          <${Face} person=${person} size="48" asleep=${!isOnline(person)} /><span class="person-name">${person.name}</span></button></li>`)}</ul>`
      : html`<p class="soft">${t('Todavía no te has conectado con nadie.', "You haven't connected with anyone yet.")}</p>`}
  </article>`;
}

// ── Dónde quedó la app ──────────────────────────────────────────────────────────

/** La primera vez que se esconde el panel: quien no lo vea en la barra de tareas creería que se cerró. */
function Hidden({ card, hovering }) {
  const { platform } = me.use();
  useLeave(card.key, 12_000, hovering);
  const where = {
    windows: t('Para abrirlo, toca su ícono en la flecha junto al reloj.', 'To open it, click its icon in the little arrow next to the clock.'),
    macos: t('Para abrirlo, toca su ícono en la barra de menús o en el Dock.', 'To open it, click its icon in the menu bar or the Dock.'),
  }[platform] ?? t('Para abrirlo, toca su ícono junto al reloj.', 'To open it, click its icon next to the clock.');
  return html`<article class="card"><header class="card-head"><img src="/comun/logo.svg" width="44" height="44" alt="" />
    <div class="grow"><h2>${t('Al Toque sigue abierto', 'Al Toque is still on')}</h2><p class="hint">${where}</p></div><${Close} id=${card.key} /></header></article>`;
}

const CARDS = { offer: Offer, pairing: Pair, message: Message, transfer: Transfer, copy: Copy, hidden: Hidden };

/** En el teléfono, arriba, como cualquier aviso. Con la app fuera de la vista no se van solas: son los avisos del sistema. */
export function HeadsUp() {
  const [host, setHost] = useState(document.body), [away, setAway] = useState(document.hidden);
  useEvent(document, 'visibilitychange', () => setAway(document.hidden));
  useEffect(() => {
    // Con una hoja abierta solo responde lo que esté dentro de ella.
    const look = () => setHost([...document.querySelectorAll('dialog[open]')].pop() ?? document.body);
    const watcher = new MutationObserver(look);
    watcher.observe(document.body, { subtree: true, childList: true, attributeFilter: ['open'] });
    return () => watcher.disconnect();
  }, []);
  return createPortal(html`<div class="heads-up"><${Cards} hovering=${away} /></div>`, host);
}

/** Todas, de la más vieja a la más nueva. */
export function Cards({ hovering }) {
  const cards = corner.use();
  people.use();
  return cards.map((card, i) => html`<${Safe} key=${card.key}><${CARDS[card.kind]} id=${card.id} card=${card} hovering=${hovering}
    newer=${cards.slice(i + 1).filter(c => c.kind === 'transfer').length} /><//>`);
}
