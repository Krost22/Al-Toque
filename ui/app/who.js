// Personas: cómo se nombran, se ordenan y se dibujan en toda la app.

import { html, t, useEffect } from '/comun/core.js';
import { attempt, confirm } from '/comun/widgets.js';
import { Avatar } from '/comun/avatars.js';
import { call, people } from './bridge.js';
import { phone } from './host.js';

export const find = id => people.get().list.find(p => p.deviceId === id);

export const isOnline = person => person?.presence === 'online';

const byName = (a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' });

/** Los compañeros: primero los favoritos, luego quien está conectado. */
export const companions = list =>
  list.filter(p => p.trusted).sort((a, b) => b.favorite - a.favorite || isOnline(b) - isOnline(a) || byName(a, b));

/** Quien tiene Al Toque abierto cerca y todavía no es compañero. */
export const nearby = list => list.filter(p => !p.trusted && isOnline(p)).sort(byName);

export const Face = ({ person, size, ...rest }) => html`<${Avatar} id=${person.character} color=${person.color ?? undefined} name=${person.name} portrait=${person.portrait} size=${size} ...${rest} />`;

/** Mientras esta ventana tiene el foco y muestra esa conversación, lo que llega ya está leído. En el teléfono basta con verla. */
export function useWatch(peer) {
  useEffect(() => {
    const report = () => call('watch', { peer: (phone ? !document.hidden : document.hasFocus()) ? peer : null });
    report();
    addEventListener('focus', report);
    addEventListener('blur', report);
    document.addEventListener('visibilitychange', report);
    return () => {
      removeEventListener('focus', report);
      removeEventListener('blur', report);
      document.removeEventListener('visibilitychange', report);
      call('watch', { peer: null });
    };
  }, [peer]);
}

/** Abrir un archivo recibido. Con un programa se pregunta antes: puede hacer cualquier cosa en el equipo. */
export async function openCarefully(open, name) {
  try {
    await open(false);
  } catch (problem) {
    if (problem.code !== 'dangerous') return void attempt(() => Promise.reject(problem));
    const sure = await confirm({
      title: t(`¿Abrir ${name}?`, `Open ${name}?`),
      text: t('Es un programa que llegó por la red. Ábrelo solo si lo esperabas y confías en quien te lo mandó.', 'This program came over the network. Open it only if you were expecting it and trust who sent it.'),
      action: t('Abrir el programa', 'Open the program'),
    });
    if (sure) attempt(() => open(true));
  }
}
