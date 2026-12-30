// Los envíos: qué pasa con cada uno, dicho en una línea, y su cordel. Los usan el panel, la esquina y las conversaciones.

import { cls, html, t, useState } from '/comun/core.js';
import { Cord } from '/comun/cord.js';
import { reason } from '/comun/errors.js';
import { count, duration, files, some, speed } from '/comun/format.js';
import { Icon } from '/comun/icons.js';
import { Button } from '/comun/widgets.js';
import { call, tell, transfers } from './bridge.js';
import { Face, find, openCarefully } from './who.js';

/** Qué se manda: el nombre si es uno, o cuántos son. */
export const what = (name, amount) => (amount === 1 && name ? name : files(amount));

export const isGood = state => state === 'completed';
export const isBad = state => state === 'failed' || state === 'partiallyCompleted';

const cordState = ({ state, finished }) =>
  isGood(state) ? 'done' : finished ? 'fail' : state === 'reconnecting' ? 'pause' : state === 'transferring' ? 'run' : 'wait';

/** Qué está pasando, en una frase corta. */
export function status(transfer) {
  const { state, peerName: who, error, errorDetail, filesDone, fileCount, fromStore } = transfer;
  const mine = transfer.direction === 'send', one = fileCount === 1, why = reason(error, errorDetail, find(transfer.peerId)?.os);
  if (transfer.stoppedByHub) return t('Lo detuvo el administrador del servidor', "The server's admin stopped it");
  switch (state) {
    case 'preparing':
      return mine ? t(`Preparando para ${who}`, `Getting ready for ${who}`) : t('Preparando', 'Getting ready');
    case 'connecting':
      return mine ? t(`Buscando a ${who}`, `Looking for ${who}`) : t(`Conectando con ${who}`, `Connecting to ${who}`);
    case 'waitingForAccept':
      return t(`Esperando a que ${who} acepte`, `Waiting for ${who} to accept`);
    case 'queued':
      return t(`En la fila de ${who}: empieza en cuanto pueda`, `In line for ${who}: it starts as soon as they can`);
    case 'transferring':
      if (fromStore) return t('Descargando', 'Downloading');
      return mine ? t(`Enviando a ${who}`, `Sending to ${who}`) : t(`Recibiendo de ${who}`, `Receiving from ${who}`);
    case 'reconnecting':
      return t(`Se cortó la conexión con ${who}: sigue en cuanto vuelva`, `Lost ${who}: it continues when they're back`);
    case 'completed':
      if (fromStore) return t('Descargado', 'Downloaded');
      return mine
        ? one ? t(`${who} lo recibió`, `${who} got it`) : t(`${who} los recibió`, `${who} got them`)
        : t(`${one ? 'Te lo' : 'Te los'} mandó ${who}`, `From ${who}`);
    case 'partiallyCompleted':
      return t(`Llegaron ${count(filesDone)} de ${count(fileCount)}: ${why}`, `${count(filesDone)} of ${count(fileCount)} arrived: ${why}`);
    case 'declined':
      return mine ? t(`${who} no lo aceptó`, `${who} declined it`) : t('No lo aceptaste', 'You declined it');
    case 'cancelled':
      return t('Cancelado', 'Cancelled');
    default:
      return mine ? t(`No le llegó a ${who}: ${why}`, `${who} didn't get it: ${why}`) : t(`No llegó: ${why}`, `It didn't arrive: ${why}`);
  }
}

/** A qué velocidad va y cuánto falta: [«88 MB/s», «faltan 5 s»]. Vacío mientras no se sepa. */
export const pace = ({ state, speed: now, secondsLeft: left }) =>
  state === 'transferring' && now > 0 ? [speed(now), left != null && t(`faltan ${duration(left)}`, `${duration(left)} left`)].filter(Boolean) : [];

/** Ocupa su línea desde el principio: así nada salta cuando cambian los números. */
const Pace = ({ of }) => of.state === 'transferring' && html`<p class="pace hint num"><span>${pace(of)[0] ?? '\u00a0'}</span><span>${pace(of)[1]}</span></p>`;

export const cancel = transfer => tell('cancel', { id: transfer.id });

const open = (transfer, folder) => openCarefully(sure => call('open_received', { id: transfer.id, folder, sure }), transfer.firstName);

/** En la lista del panel, la X cancela. En una tarjeta (`onHide`) solo la esconde, como en cualquier aviso, y cancelar se dice. */
function Stop({ onCancel, onHide }) {
  if (!onHide) return html`<${Button} icon="close" kind="quiet" size="small" aria-label=${t('Cancelar', 'Cancel')} title=${t('Cancelar', 'Cancel')} onClick=${onCancel} />`;
  return html`<${Button} kind="quiet" size="small" onClick=${onCancel}>${t('Cancelar', 'Cancel')}<//><${HideCard} onHide=${onHide} />`;
}

const HideCard = ({ onHide }) => html`<${Button} icon="close" kind="quiet" size="small" aria-label=${t('Cerrar', 'Close')} onClick=${() => void onHide()} />`;

/** Lo que se puede hacer con un envío, según cómo va. */
function Actions({ transfer, onHide }) {
  const { finished, canOpen, canRetry, state, fileCount } = transfer;
  if (!finished) return html`<${Stop} onCancel=${() => cancel(transfer)} onHide=${onHide} />`;
  const act = work => () => (onHide?.(), work());
  return html`
    ${canRetry && !isGood(state) && html`<${Button} icon="retry" size="small" onClick=${act(() => tell('retry', { id: transfer.id }))}>${t('Reintentar', 'Try again')}<//>`}
    ${canOpen && fileCount === 1 && html`<${Button} size="small" onClick=${act(() => open(transfer, false))}>${t('Abrir', 'Open')}<//>`}
    ${canOpen && html`<${Button} icon="folder" kind=${fileCount === 1 && 'quiet'} size="small" aria-label=${t('Mostrar en la carpeta', 'Show in folder')} title=${t('Mostrar en la carpeta', 'Show in folder')}
      onClick=${act(() => open(transfer, true))}>${fileCount > 1 && t('Ver', 'Show')}<//>`}
    ${onHide && html`<${HideCard} onHide=${onHide} />`}`;
}

export function TransferRow({ transfer, onHide }) {
  const title = what(transfer.firstName, transfer.fileCount);
  return html`<div class=${cls('transfer', transfer.finished && 'finished', isBad(transfer.state) && 'lost')}>
    <${Face} person=${{ ...transfer, name: transfer.peerName }} size="38"
      mood=${isGood(transfer.state) ? 'happy' : isBad(transfer.state) ? 'sad' : 'focused'} />
    <div class="transfer-text">
      <b class="ellipsis" title=${title}>${title}</b>
      <span class=${cls('transfer-status', isBad(transfer.state) && 'bad')}>${status(transfer)}</span>
    </div>
    <div class="transfer-actions"><${Actions} transfer=${transfer} onHide=${onHide} /></div>
    <${Cord} progress=${transfer.fraction} files=${transfer.fileCount} state=${cordState(transfer)} label=${title} />
    <${Pace} of=${transfer} />
  </div>`;
}

/** Lo mismo a varias personas: un solo cordel, y el de cada una si se quiere mirar. */
export function BatchRow({ batch, onHide }) {
  const [opened, setOpened] = useState(false);
  const [first] = batch, title = what(first.firstName, first.fileCount), running = batch.filter(one => !one.finished);
  const arrived = batch.filter(one => isGood(one.state)), lost = batch.filter(one => one.finished && !isGood(one.state));
  const line = running.length
    ? t(`Enviando a ${some(running.map(one => one.peerName))}`, `Sending to ${some(running.map(one => one.peerName))}`)
    : lost.length
      ? t(`No le llegó a ${some(lost.map(one => one.peerName))}`, `${some(lost.map(one => one.peerName))} didn't get it`)
      : t(`Lo recibieron ${some(arrived.map(one => one.peerName))}`, `${some(arrived.map(one => one.peerName))} got it`);
  const failed = !running.length && lost.length > 0, moving = running.filter(one => one.state === 'transferring');
  // Terminan cuando termina la última.
  const whole = { state: moving.length ? 'transferring' : '', speed: moving.reduce((sum, one) => sum + one.speed, 0), secondsLeft: moving.length ? Math.max(...moving.map(one => one.secondsLeft ?? 0)) || null : null };
  return html`<div class="batch">
    <div class="transfer">
      <span class="stack">${batch.slice(0, 3).map(
        one => html`<${Face} key=${one.id} person=${{ ...one, name: one.peerName }} size="28" />`,
      )}</span>
      <button type="button" class="transfer-text" aria-expanded=${opened} onClick=${() => setOpened(!opened)}>
        <b class="ellipsis">${title}</b>
        <span class=${cls('transfer-status', failed && 'bad')}>${line} <${Icon} name="chevronDown" size="14" /></span>
      </button>
      <div class="transfer-actions">
        ${running.length > 0 && html`<${Stop} onCancel=${() => Promise.all(running.map(cancel))} onHide=${onHide} />`}
        ${failed && html`<${Button} icon="retry" size="small" onClick=${() => (onHide?.(), Promise.all(lost.map(one => tell('retry', { id: one.id }))))}>${t('Reintentar', 'Try again')}<//>`}
        ${onHide && !running.length && html`<${HideCard} onHide=${onHide} />`}
      </div>
      <${Cord} progress=${batch.reduce((sum, one) => sum + (one.finished ? 1 : one.fraction), 0) / batch.length} files=${batch.length}
        state=${failed ? 'fail' : running.length ? (moving.length ? 'run' : 'wait') : 'done'} label=${title} />
      <${Pace} of=${whole} />
    </div>
    ${opened && html`<ul class="batch-each">${batch.map(
      one => html`<li key=${one.id}><span class="num">${[status(one), ...pace(one)].join(', ')}</span>
        <${Cord} progress=${one.fraction} files=${one.fileCount} state=${cordState(one)} label=${one.peerName} /></li>`,
    )}</ul>`}
  </div>`;
}

/** Junta los que salieron de la misma acción. */
export function grouped(list) {
  const groups = new Map();
  for (const transfer of list) {
    const key = transfer.batch ?? transfer.id;
    groups.set(key, [...(groups.get(key) ?? []), transfer]);
  }
  return [...groups];
}

export const AnyRow = ({ group, onHide }) =>
  group.length > 1 ? html`<${BatchRow} batch=${group} onHide=${onHide} />` : html`<${TransferRow} transfer=${group[0]} onHide=${onHide} />`;

/** Solo lo que está en marcha: al terminar pasa a «Lo último». Va abajo, en su sitio: arriba movería a las personas bajo el cursor. */
export function Moving() {
  const running = grouped(transfers.use()).filter(([, group]) => group.some(one => !one.finished));
  return running.length > 0 && html`<section class="moving">${running.map(([key, group]) => html`<${AnyRow} key=${key} group=${group} />`)}</section>`;
}
