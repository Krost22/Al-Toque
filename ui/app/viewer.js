// Las fotos de una conversación a pantalla completa.

import { html, mount, useEffect, useEvent, useState } from '/comun/core.js';
import { Viewer } from '/comun/viewer.js';
import { Safe, Toasts } from '/comun/widgets.js';
import { call, me, onEvent, start, tell } from './bridge.js';
import { place } from './route.js';

function Photos() {
  const [[peer, message, index], setPlace] = useState(place()), [items, setItems] = useState(null);
  me.use();
  useEvent(window, 'hashchange', () => setPlace(place()));
  useEffect(() => onEvent('go', to => (location.hash = to)), []);
  useEffect(() => void call('photos', { peer }).then(setItems, () => setItems([])), [peer, message, index]);
  const close = () => call('close_window');
  if (!items) return null;
  const start = items.findIndex(item => item.path === `${message}/${index}`);
  if (start < 0) return void close();
  const save = item => {
    const [from, at] = item.path.split('/');
    return tell('save_photo', { peer, message: from, index: Number(at) });
  };
  return html`<${Viewer} key=${`${message}/${index}`} items=${items} start=${start} urlOf=${item => `/photo/${peer}/${item.path}`} onDownload=${save} onClose=${close} />`;
}

start(['me'], () => mount(html`<${Safe}><${Photos} /><${Toasts} /><//>`));
