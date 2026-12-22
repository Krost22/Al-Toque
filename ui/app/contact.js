// Lo que se puede hacer con un compañero, desde su ficha o desde su conversación.

import { html, t } from '/comun/core.js';
import { Button, Sheet, ask, fail, prompt } from '/comun/widgets.js';
import { call, tell } from './bridge.js';

/** Abre el diálogo del sistema para elegir «files», «folders» o «photos». Con `to` (una lista) sale directo; si no, espera a quién. */
export const choose = (what, to) => tell('choose', { what, to });

export const change = (person, what) => tell('change_contact', { peer: person.deviceId, change: what });

export async function pinChat(peer) {
  if (!(await call('pin', { peer }))) fail(t('Ya hay cuatro chats fijados: cierra uno primero.', 'Four chats are already pinned: close one first.'));
}

export const rename = ({ deviceId: peer, name, ownName }) =>
  prompt({
    title: t(`¿Cómo quieres llamar a ${name}?`, `What do you want to call ${name}?`),
    label: ownName ? t(`Se puso «${ownName}». Este nombre solo lo ves tú.`, `They go by “${ownName}”. Only you see this name.`) : t('Este nombre solo lo ves tú.', 'Only you see this name.'),
    value: name,
    action: t('Guardar', 'Save'),
    save: text => call('change_contact', { peer, change: { name: text } }),
  });

const ForgetSheet = ({ name, close }) => html`<${Sheet} title=${t(`¿Quitar a ${name}?`, `Remove ${name}?`)} onClose=${() => close(null)}>
  <p>${t(
    'Se borra la conversación y, para volver a enviarse cosas, tendrán que conectarse otra vez.',
    "The conversation is deleted, and to send things again you'll have to reconnect.",
  )}</p>
  <footer class="sheet-actions">
    <${Button} kind="quiet" onClick=${() => void close('block')}>${t('Quitar y bloquear', 'Remove and block')}<//>
    <${Button} kind="danger" data-focus onClick=${() => void close('forget')}>${t('Quitar', 'Remove')}<//>
  </footer>
<//>`;

/** Falso si se arrepintió. */
export async function forget({ deviceId: peer, name }) {
  const answer = await ask(close => html`<${ForgetSheet} name=${name} close=${close} />`);
  return !!answer && !!(await tell('forget_contact', { peer, block: answer === 'block' }));
}
