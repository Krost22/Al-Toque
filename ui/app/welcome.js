// La primera vez: cómo te llamas y las tres cosas que hay que saber.

import { html, t, useState } from '/comun/core.js';
import { Avatar } from '/comun/avatars.js';
import { Chasqui } from '/comun/chasqui.js';
import { Icon } from '/comun/icons.js';
import { Button, Field } from '/comun/widgets.js';
import { dragWindow, tell } from './bridge.js';
import { Hide } from './header.js';
import { phone } from './host.js';
import { StartedApart } from './notice.js';
import { go } from './route.js';
import { AvatarSheet } from './settings.js';

const save = change => tell('change_settings', { change });

export const Tips = () => {
  const windows = navigator.userAgent.includes('Windows');
  const tip = (icon, title, text) => html`<li><span class="tip-icon"><${Icon} name=${icon} size="22" /></span><div><h3>${title}</h3><p class="soft">${text}</p></div></li>`;
  return html`<ul class="tips">
    ${tip('plus', t('Conéctate una vez con cada persona', 'Connect once with each person'), t('Los dos ven el mismo número, lo confirman y listo.', 'You both see the same number, confirm it, and that is it.'))}
    ${phone
      ? tip('send', t('Toca «Enviar archivos» y elige a quién', 'Tap “Send files” and choose who'), t('O, desde cualquier app, toca «Compartir» y luego Al Toque.', 'Or, from any app, tap “Share” and then Al Toque.'))
      : tip('send', t('Suelta archivos sobre alguien', 'Drop files on someone'), windows
        ? t('O haz clic derecho en cualquier archivo y elige «Enviar con Al Toque».', 'Or right-click any file and choose “Send with Al Toque”.')
        : t('O toca «Enviar archivos» y elige a quién.', 'Or tap “Send files” and choose who.'))}
    ${tip('message', t('Toca a alguien para escribirle', 'Tap someone to write to them'), t('Lo que se manden, archivos y mensajes, queda junto en su conversación.', 'Everything you send, files and messages, stays together in your conversation.'))}
  </ul>`;
};

/** `named`: ya dijo cómo se llama. Va en la dirección para seguir ahí si el panel se escondió un rato. */
export function Welcome({ mine, named }) {
  const [name, setName] = useState(mine.name), [picking, setPicking] = useState(false);
  const next = async event => {
    event.preventDefault();
    await save({ name });
    go('consejos');
  };
  const finish = async () => {
    await save({ welcomeDone: true, tutorialDone: true });
    go('');
  };
  return html`<header class="top page-top slim" onMouseDown=${dragWindow}><span class="grow" /><${Hide} /></header>
    <main class="scroll welcome" data-unsaved=${name === mine.name ? undefined : ''}>
      ${mine.settings.startedApart && html`<${StartedApart} />`}
      ${!named
        ? html`<${Chasqui} state="attentive" size="148" />
            <h1>${t('Hola, soy Chasqui', "Hi, I'm Chasqui")}</h1>
            <p class="soft">${t('Llevo tus archivos y mensajes a los equipos de tu red. Directo, cifrado y sin pasar por internet.', 'I carry your files and messages to the devices on your network. Straight there, encrypted, without going through the internet.')}</p>
            <form onSubmit=${next}>
              <div class="who-am-i">
                <button type="button" class="avatar-button" aria-label=${t('Cambiar tu avatar', 'Change your avatar')} onClick=${() => setPicking(true)}>
                  <${Avatar} id=${mine.avatar} color=${mine.color} name=${name} portrait=${mine.portrait} size="72" /><i><${Icon} name="pencil" size="14" /></i></button>
                <${Field} label=${t('¿Cómo te llamas?', "What's your name?")} hint=${t('Así te verán los demás en la red.', "It's how others on the network will see you.")}>
                  <input value=${name} maxlength="32" data-focus onInput=${e => setName(e.currentTarget.value)} /><//>
              </div>
              <${Button} kind="primary" type="submit" disabled=${!name.trim()}>${t('Continuar', 'Continue')}<//>
            </form>`
        : html`<h1>${t('Cómo se usa', 'How it works')}</h1><${Tips} />
            <${Button} kind="primary" onClick=${finish}>${t('Empezar', 'Get started')}<//>`}
    </main>
    ${picking && html`<${AvatarSheet} onClose=${() => setPicking(false)} />`}`;
}
