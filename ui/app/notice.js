// Lo que conviene saber ahora mismo, encima de todo. Uno por vez: lo primero que haya.

import { cls, html, t, useState } from '/comun/core.js';
import { Icon } from '/comun/icons.js';
import { Button, confirm } from '/comun/widgets.js';
import { call, people, tell, update } from './bridge.js';
import { phone } from './host.js';

const Banner = ({ icon, warn, text, children }) => html`<div class=${cls('banner', warn && 'warn')}>
  <${Icon} name=${icon} /><p class="grow">${text}</p>${children && html`<div class="banner-actions">${children}</div>`}</div>`;

export async function installUpdate() {
  const sure = !(await call('is_busy')) || (await confirm({
    title: t('Hay envíos en curso', 'Transfers in progress'),
    text: t('Si actualizas ahora, se cortan. Después los puedes reintentar.', "If you update now they'll be cut off. You can retry them later."),
    action: t('Actualizar igual', 'Update anyway'),
  }));
  if (sure) await tell('install_update');
}

const NEWS = 'https://github.com/Krost22/Al-Toque/releases/latest';

/** Los datos de siempre no se dejaron abrir y se empezó aparte: la persona tiene que saber que no se perdieron. */
export const StartedApart = () => html`<${Banner} warn icon="shieldAlert" text=${t(
  'No se pudo abrir lo que tenías (tu gente, tus chats y tus ajustes), pero sigue guardado. Si este es tu equipo de siempre, reinícialo y abre Al Toque otra vez antes de volver a conectarte con nadie.',
  "What you had (your people, chats and settings) couldn't be opened, but it's still saved. If this is your usual device, restart it and open Al Toque again before connecting with anyone.",
)}><${Button} size="small" onClick=${() => tell('change_settings', { change: { startedApart: false } })}>${t('Entendido', 'Got it')}<//><//>`;

export function Notice({ mine }) {
  const { merge } = people.use(), { state, version, justUpdated } = update.use(), [later, setLater] = useState('');
  if (mine.paused) {
    return html`<${Banner} warn icon="shieldAlert" text=${t('Tu PC marca esta red como pública, así que no recibes nada.', "Your PC marks this network as public, so you're not receiving anything.")}>
      <${Button} size="small" onClick=${() => tell('allow_network')}>${t('Confío en esta red', 'I trust this network')}<//><//>`;
  }
  if (merge) {
    const answer = accept => () => call('answer_merge', { accept });
    return html`<${Banner} icon="users" text=${t(`Ya tenías a alguien llamado ${merge.name}. ¿Es la misma persona, con el equipo reinstalado?`, `You already had someone called ${merge.name}. Is it the same person after a reinstall?`)}>
      <${Button} size="small" onClick=${answer(false)}>${t('Es otra', "It's not")}<//>
      <${Button} size="small" kind="primary" onClick=${answer(true)}>${t('Sí, unir', 'Yes, merge')}<//><//>`;
  }
  if (mine.settings.startedApart) return html`<${StartedApart} />`;
  if (mine.tampered) {
    return html`<${Banner} warn icon="shieldAlert" text=${t(
      'Algo cambió la lista de compañeros por fuera de Al Toque. Por seguridad se descartó: hay que volver a conectarse.',
      'Something changed your contact list from outside Al Toque. It was discarded for safety: you need to connect again.',
    )} />`;
  }
  if (justUpdated) {
    return html`<${Banner} icon="sparkles" text=${t(`Al Toque se actualizó a la ${mine.version}. Tu gente, tus chats y tus ajustes siguen aquí.`, `Al Toque was updated to ${mine.version}. Your people, chats and settings are still here.`)}>
      <${Button} size="small" kind="quiet" onClick=${() => tell('open_link', { url: NEWS })}>${t('Ver novedades', "What's new")}<//>
      <${Button} size="small" kind="primary" onClick=${() => tell('update_seen')}>${t('Entendido', 'Got it')}<//><//>`;
  }
  if (state === 'ready' && later !== version) {
    return html`<${Banner} icon="sparkles" text=${t(`Al Toque ${version} está lista.`, `Al Toque ${version} is ready.`)}>
      <${Button} size="small" kind="quiet" onClick=${() => void setLater(version)}>${t('Después', 'Later')}<//>
      <${Button} size="small" kind="primary" onClick=${installUpdate}>${phone ? t('Instalar', 'Install') : t('Reiniciar', 'Restart')}<//><//>`;
  }
  return null;
}
