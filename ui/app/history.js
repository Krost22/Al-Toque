// Todo lo enviado y recibido.

import { html, t, useEffect, useState } from '/comun/core.js';
import { Icon } from '/comun/icons.js';
import { Button, confirm } from '/comun/widgets.js';
import { call, recent, tell } from './bridge.js';
import { PageHead } from './header.js';
import { RecentRow } from './home.js';

const plain = text => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();

export function History() {
  const [list, setList] = useState(null), [text, setText] = useState(''), latest = recent.use();
  useEffect(() => void call('history').then(setList), [latest]);
  const wanted = plain(text.trim());
  const shown = (list ?? []).filter(entry => !wanted || plain([entry.peerName, ...entry.names].join(' ')).includes(wanted));
  const clear = async () => {
    const sure = await confirm({ title: t('¿Borrar el historial?', 'Clear the history?'), text: t('Los archivos recibidos y las conversaciones se quedan.', 'Received files and conversations stay.'), action: t('Borrar', 'Clear') });
    if (sure) tell('clear_history');
  };
  return html`<${PageHead} title=${t('Enviado y recibido', 'Sent and received')}>
      ${list?.length > 0 && html`<${Button} icon="trash" kind="quiet" aria-label=${t('Borrar el historial', 'Clear the history')} onClick=${clear} />`}<//>
    <main class="scroll">
      ${list?.length > 8 && html`<label class="search"><${Icon} name="search" /><input type="search" value=${text} placeholder=${t('Buscar por archivo o persona', 'Search by file or person')}
        aria-label=${t('Buscar', 'Search')} onInput=${e => setText(e.currentTarget.value)} /></label>`}
      ${list && !shown.length && html`<div class="empty tall"><p>${list.length ? t('Nada coincide con lo que buscas.', 'Nothing matches your search.') : t('Aquí aparecerá lo que envíes y recibas.', 'What you send and receive will show up here.')}</p></div>`}
      <ul class="block">${shown.map(entry => html`<${RecentRow} key=${entry.id} entry=${entry} />`)}</ul>
    </main>`;
}
