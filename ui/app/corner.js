// La ventana de la esquina: mide lo que miden sus tarjetas.

import { html, mount, useLayoutEffect, useRef, useState } from '/comun/core.js';
import { MenuHost, Toasts } from '/comun/widgets.js';
import { call, me, start } from './bridge.js';
import { Cards } from './cards.js';

function Corner() {
  const box = useRef(), [hovering, setHovering] = useState(false), language = me.use().settings.language;
  useLayoutEffect(() => {
    const measure = () => call('fit', { height: box.current.offsetHeight });
    const watcher = new ResizeObserver(measure);
    watcher.observe(box.current);
    return () => watcher.disconnect();
  }, []);
  return html`<div class="corner" key=${language} ref=${box} onPointerEnter=${() => setHovering(true)} onPointerLeave=${() => setHovering(false)}>
    <${Cards} hovering=${hovering} />
  </div>`;
}

start(['me', 'people', 'transfers', 'offers', 'pairing', 'corner'], () => mount(html`<${Corner} /><${Toasts} /><${MenuHost} />`));
