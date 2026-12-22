// La ventana de las fotos.

import { html, mount, useEffect, useEvent, useState } from '/comun/core.js';
import { Safe, Toasts } from '/comun/widgets.js';
import { call, me, onEvent, start, tell } from './bridge.js';
import { Photos } from './photos.js';
import { place } from './route.js';

function Window() {
  const [[peer, message, index], setPlace] = useState(place());
  me.use();
  useEvent(window, 'hashchange', () => setPlace(place()));
  useEffect(() => onEvent('go', to => (location.hash = to)), []);
  const save = item => {
    const [from, at] = item.path.split('/');
    return tell('save_photo', { peer, message: from, index: Number(at) });
  };
  return html`<${Photos} peer=${peer} message=${message} index=${index} onSave=${save} onClose=${() => call('close_window')} />`;
}

start(['me'], () => mount(html`<${Safe}><${Window} /><${Toasts} /><//>`));
