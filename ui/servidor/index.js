// Lo que ve cualquiera de la red al abrir la dirección del servidor en el navegador: los almacenes, para mirar y descargar.

import { html, mount, t, useEffect, useEvent, useState } from '/comun/core.js';
import { Browser, StoreTile } from '/comun/browser.js';
import { Chasqui } from '/comun/chasqui.js';
import { Icon } from '/comun/icons.js';
import { Button, MenuHost, Safe, Toasts, copyText } from '/comun/widgets.js';
import { get, go, listen, place, source } from './api.js';

const APP = 'https://github.com/Krost22/Al-Toque/releases/latest';

const shareable = {
  ...source,
  link: (store, item) => copyText(`${location.origin}/#/ver/${store.id}/${item.path.split('/').map(encodeURIComponent).join('/')}`, t('Enlace copiado', 'Link copied')),
};

function Page() {
  const [hub, setHub] = useState(null), [problem, setProblem] = useState(''), [where, setWhere] = useState(place()), [versions, setVersions] = useState({});
  const load = () =>
    get('/api/hub').then(
      found => (setHub(found), setProblem('')),
      error => setProblem(error.message),
    );
  useEffect(() => {
    load();
    return listen('/api/events', event => {
      if (event.event === 'store') setVersions(now => ({ ...now, [event.id]: (now[event.id] || 0) + 1 }));
      load();
    }, load);
  }, []);
  useEvent(window, 'hashchange', () => setWhere(place()));
  useEffect(() => {
    if (hub) document.title = hub.name;
  }, [hub?.name]);

  if (!hub) {
    return problem
      ? html`<div class="empty tall"><${Chasqui} state="error" size="130" /><p>${problem}</p>
          <${Button} icon="retry" onClick=${load}>${t('Reintentar', 'Try again')}<//></div>`
      : null;
  }
  const only = hub.stores.length === 1 ? hub.stores[0] : null;
  const [page, id, path] = where, store = page === 'ver' ? hub.stores.find(s => s.id === id) : only;
  return html`<div class="public">
    <header class="bar">
      <a class="brand" href="#/"><img src="/servidor/logo.svg" width="32" height="32" alt="" /><span>${hub.name}</span></a>
      <a class="btn small" href=${APP} target="_blank" rel="noreferrer"><${Icon} name="download" size="16" />${t('Descargar la app', 'Get the app')}</a>
    </header>
    <main class="page">
      ${store
        ? html`<${Browser} key=${store.id} source=${shareable} store=${store} path=${page === 'ver' ? path : ''} version=${versions[store.id]}
            onPath=${to => go('ver', store.id, to)} onBack=${only ? null : () => go('')} />`
        : hub.stores.length
          ? html`<h1>${t('Almacenes', 'Libraries')}</h1>
              <ul class="stores">${hub.stores.map(s => html`<${StoreTile} key=${s.id} store=${s} onOpen=${() => go('ver', s.id)} />`)}</ul>`
          : html`<div class="empty tall"><${Chasqui} size="130" />
              <h2>${t('Todavía no hay nada para compartir', 'Nothing shared yet')}</h2>
              <p>${t('Cuando el administrador de este servidor cree un almacén, aparecerá aquí.', 'When this server’s admin creates a library, it will show up here.')}</p></div>`}
    </main>
  </div>`;
}

mount(html`<${Safe}><${Page} /><//><${Toasts} /><${MenuHost} />`);
