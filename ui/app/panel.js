// El panel: la gente, lo que se está enviando y poco más.

import { html, mount, t, useEffect, useEvent, useState } from '/comun/core.js';
import { MenuHost, Safe, Toasts, toast } from '/comun/widgets.js';
import { hubs, me, onEvent, start, tell } from './bridge.js';
import { Conversation } from './conversation.js';
import { acceptDrops, hold } from './drop.js';
import { Header } from './header.js';
import { History } from './history.js';
import { Home } from './home.js';
import { Library } from './libraries.js';
import { go, place } from './route.js';
import { Settings } from './settings.js';
import { Welcome } from './welcome.js';

function Page({ page, rest }) {
  switch (page) {
    case 'chat':
      return html`<${Conversation} key=${rest[0]} peer=${rest[0]} onBack=${() => go('')} />`;
    case 'almacen':
      return html`<${Library} hub=${rest[0]} store=${rest[1]} path=${rest.slice(2).join('/')} />`;
    case 'ajustes':
      return html`<${Settings} />`;
    case 'historial':
      return html`<${History} />`;
    default:
      return html`<${Header} /><${Home} tab=${page === 'almacenes' && hubs.get().length ? page : ''} asked=${page} />`;
  }
}

function Panel() {
  const mine = me.use(), [[page, ...rest], setPlace] = useState(place());
  hubs.use();
  useEvent(window, 'hashchange', () => setPlace(place()));
  useEffect(() => {
    acceptDrops(paths => {
      hold(paths);
      go('');
    });
    onEvent('go', to => go(...to.split('/').filter(Boolean)));
    onEvent('refused', () => toast(t('El servidor de tu red no permite recibir de cualquiera.', "Your network's server doesn't allow receiving from everyone."), { kind: 'error' }));
  }, []);
  useEvent(window, 'keydown', event => {
    if (event.key !== 'Escape' || event.defaultPrevented || document.querySelector('dialog[open], .menu')) return;
    if (page) go('');
    else tell('close_window');
  });
  if (!mine.settings.welcomeDone) return html`<div class="window"><${Welcome} mine=${mine} /></div>`;
  return html`<div class="window"><${Page} page=${page} rest=${rest} /></div>`;
}

// Al cambiar de idioma se vuelve a dibujar todo.
const Root = () => {
  const language = me.use().settings.language;
  return html`<${Safe} key=${language}><${Panel} /><${Toasts} /><${MenuHost} /><//>`;
};

start(['me', 'people', 'transfers', 'pairing', 'hubs', 'recent', 'pending', 'update'], () => mount(html`<${Root} />`));
