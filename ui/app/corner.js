// La ventana de la esquina: mide lo que miden sus tarjetas.

import { html, mount, useLayoutEffect, useRef, useState } from '/comun/core.js';
import { MenuHost, Toasts } from '/comun/widgets.js';
import { call, corner, me, start } from './bridge.js';
import { Cards } from './cards.js';

function Corner() {
  const box = useRef(), [hovering, setHovering] = useState(false), language = me.use().settings.language, cards = corner.use().length;
  // Si no caben todas, a la vista queda la última, que es la que puede esperar una respuesta.
  useLayoutEffect(() => {
    if (!hovering) document.body.scrollTop = document.body.scrollHeight;
  }, [cards, hovering]);
  useLayoutEffect(() => {
    let last = -1;
    const measure = () => {
      const height = box.current?.offsetHeight;
      if (height === undefined || height === last) return;
      last = height;
      call('fit', { height });
    };
    // Con la ventana todavía escondida, WebKit (Linux y macOS) no avisa de los tamaños: hay que mirar también qué cambió.
    const sizes = new ResizeObserver(measure), changes = new MutationObserver(measure);
    sizes.observe(box.current);
    changes.observe(box.current, { childList: true, subtree: true, characterData: true, attributes: true });
    measure();
    return () => {
      sizes.disconnect();
      changes.disconnect();
    };
  }, []);
  return html`<div class="corner" key=${language} ref=${box} onPointerEnter=${() => setHovering(true)} onPointerLeave=${() => setHovering(false)}>
    <${Cards} hovering=${hovering} />
  </div>`;
}

start(['me', 'people', 'transfers', 'offers', 'pairing', 'corner'], () => mount(html`<${Corner} /><${Toasts} /><${MenuHost} />`));
