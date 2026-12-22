// Las fotos de una conversación a pantalla completa.

import { html, useEffect, useState } from '/comun/core.js';
import { Viewer } from '/comun/viewer.js';
import { call } from './bridge.js';

/** Empieza por la foto `index` de ese mensaje. `onSave` guarda una copia; sin él no se ofrece. */
export function Photos({ peer, message, index, onSave, onClose }) {
  const [items, setItems] = useState(null);
  useEffect(() => void call('photos', { peer }).then(setItems, () => setItems([])), [peer, message, index]);
  const start = items?.findIndex(item => item.path === `${message}/${index}`);
  useEffect(() => {
    if (start < 0) onClose();
  }, [start]);
  if (!items || start < 0) return null;
  return html`<${Viewer} key=${`${message}/${index}`} items=${items} start=${start} urlOf=${item => `/photo/${peer}/${item.path}`} onDownload=${onSave} onClose=${onClose} />`;
}
