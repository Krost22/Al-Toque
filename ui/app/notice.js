// Lo que conviene saber ahora mismo, encima de todo. Uno por vez: lo primero que haya.

import { cls, html, t, useState } from '/comun/core.js';
import { Icon } from '/comun/icons.js';
import { Button, confirm } from '/comun/widgets.js';
import { call, people, tell, update } from './bridge.js';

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

export function Notice({ mine }) {
  const { merge } = people.use(), { state, version } = update.use(), [later, setLater] = useState('');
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
  if (mine.tampered) {
    return html`<${Banner} warn icon="shieldAlert" text=${t(
      'Algo cambió la lista de compañeros por fuera de Al Toque. Por seguridad se descartó: hay que volver a conectarse.',
      'Something changed your contact list from outside Al Toque. It was discarded for safety: you need to connect again.',
    )} />`;
  }
  if (state === 'ready' && later !== version) {
    return html`<${Banner} icon="sparkles" text=${t(`Al Toque ${version} está lista.`, `Al Toque ${version} is ready.`)}>
      <${Button} size="small" kind="quiet" onClick=${() => void setLater(version)}>${t('Después', 'Later')}<//>
      <${Button} size="small" kind="primary" onClick=${installUpdate}>${t('Reiniciar', 'Restart')}<//><//>`;
  }
  return null;
}
