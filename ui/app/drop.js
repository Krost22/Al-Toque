// Arrastrar archivos desde el explorador. Los trae el programa, no la página: así llegan con su ruta y nada se copia a memoria.

import { shared } from '/comun/core.js';
import { call, onEvent, tell } from './bridge.js';

/** Sobre qué están los archivos ahora: `null` si no se arrastra nada, "" si no apuntan a nadie, o el `data-drop` de alguien. */
export const over = shared(null);

const target = ({ x, y }) => {
  const under = document.elementFromPoint(x / devicePixelRatio, y / devicePixelRatio);
  return under?.closest('[data-drop]')?.dataset.drop ?? '';
};

/** `onLoose` recibe lo que se soltó sin apuntar a nadie. */
export function acceptDrops(onLoose) {
  onEvent('tauri://drag-enter', ({ paths, position }) => paths.length && over.set(target(position)));
  onEvent('tauri://drag-over', ({ position }) => over.get() !== null && over.set(target(position)));
  onEvent('tauri://drag-leave', () => over.set(null));
  onEvent('tauri://drag-drop', ({ paths, position }) => {
    const people = target(position).split(' ').filter(Boolean);
    over.set(null);
    if (!paths.length) return;
    if (people.length) tell('send', { to: people, paths });
    else onLoose(paths);
  });
}

export const hold = paths => call('set_pending', { paths });
