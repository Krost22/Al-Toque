// La cabecera: quién soy y quién me puede enviar.

import { cls, html, t, useTick } from '/comun/core.js';
import { Avatar } from '/comun/avatars.js';
import { duration } from '/comun/format.js';
import { Icon } from '/comun/icons.js';
import { Button, openMenu, toast } from '/comun/widgets.js';
import { call, dragWindow, me, tell } from './bridge.js';
import { phone } from './host.js';
import { go } from './route.js';

/** Quién puede enviarme, en una línea. */
export function receiving(mine) {
  if (mine.paused) return ['alert', t('En pausa: la red es pública', 'Paused: this network is public')];
  if (mine.mode === 'nobody') return ['off', t('No recibes de nadie', 'Nobody can send to you')];
  if (mine.mode === 'contacts') return ['on', t('Te pueden enviar tus compañeros', 'Your contacts can send to you')];
  const left = (new Date(mine.everyoneUntil) - Date.now()) / 1000;
  return ['open', mine.everyoneUntil && left > 0 ? t(`Te puede enviar cualquiera por ${duration(left)}`, `Anyone can send to you for ${duration(left)}`) : t('Te puede enviar cualquiera', 'Anyone can send to you')];
}

export function chooseMode(anchor, mine) {
  const set = mode => async () => {
    if (!(await call('set_mode', { mode }))) toast(t('El servidor de tu red no lo permite.', "Your network's server doesn't allow it."), { kind: 'error' });
  };
  const option = (mode, icon, text, hint, disabled) => ({ icon, text, hint, disabled, checked: mine.mode === mode, run: set(mode) });
  openMenu(anchor, [
    option('contacts', 'users', t('Tus compañeros', 'Your contacts'), t('Quienes ya conectaste', 'People you already connected with')),
    option(
      'everyone', 'globe', t('Cualquiera, por 10 minutos', 'Anyone, for 10 minutes'),
      mine.noEveryone ? t('El servidor de tu red no lo permite', "Your network's server doesn't allow it") : t('Tú aceptas cada envío', 'You accept each transfer'), mine.noEveryone,
    ),
    option('nobody', 'eyeOff', t('Nadie', 'Nobody'), t('Los demás no te ven', "Others can't see you")),
  ]);
}

export function Header() {
  const mine = me.use(), [state, text] = receiving(mine);
  useTick(mine.everyoneUntil ? 10_000 : 0);
  return html`<header class="top" onMouseDown=${e => dragWindow(e, () => tell('reset_panel'))}>
    <button type="button" class="me" aria-haspopup="menu" onClick=${e => chooseMode(e.currentTarget, mine)}>
      <${Avatar} id=${mine.avatar} color=${mine.color} name=${mine.name} size="42" asleep=${mine.mode === 'nobody'} />
      <span class="me-text"><b class="ellipsis">${mine.name}</b>
        <span class=${cls('me-status', `is-${state}`)}><i /><span class="ellipsis">${text}</span><${Icon} name="chevronDown" size="14" /></span></span>
    </button>
    <span class="grow" />
    <${Button} icon="settings" kind="quiet" aria-label=${t('Ajustes', 'Settings')} title=${t('Ajustes', 'Settings')} onClick=${() => go('ajustes')} />
    <${Hide} />
  </header>`;
}

/** Esconde la ventana. En macOS lo hacen los botones del sistema, y en un teléfono no hay ventana. */
export const Hide = () =>
  phone || document.documentElement.classList.contains('is-mac')
    ? null
    : html`<${Button} icon="minus" kind="quiet" aria-label=${t('Esconder', 'Hide')} title=${t('Esconder (sigues recibiendo)', 'Hide (you keep receiving)')} onClick=${() => call('close_window')} />`;

/** La cabecera de las páginas a las que se entra desde el inicio. */
export const PageHead = ({ title, onBack = () => go(''), children }) => html`<header class="top page-top" onMouseDown=${dragWindow}>
  <${Button} icon="chevronLeft" kind="quiet" aria-label=${t('Volver', 'Back')} onClick=${() => void onBack()} />
  <h1 class="ellipsis grow">${title}</h1>${children}<${Hide} />
</header>`;
