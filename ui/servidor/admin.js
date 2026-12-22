// El panel de quien administra.

import { cls, html, mount, t, useEffect, useEvent, useState } from '/comun/core.js';
import { Icon } from '/comun/icons.js';
import { MenuHost, Safe, Toasts } from '/comun/widgets.js';
import { Activity } from './activity.js';
import { get, place, post, whenSignedOut } from './api.js';
import { Devices } from './devices.js';
import { Login, Setup } from './enter.js';
import { Home } from './home.js';
import { Settings } from './settings.js';
import { lost, overview, start, waiting } from './state.js';
import { Stores } from './stores.js';
import { UploadBar } from './uploads.js';

const pages = () => [
  ['', 'home', t('Inicio', 'Home')],
  ['almacenes', 'store', t('Almacenes', 'Libraries')],
  ['equipos', 'monitor', t('Equipos', 'Devices')],
  ['actividad', 'history', t('Actividad', 'Activity')],
  ['ajustes', 'settings', t('Ajustes', 'Settings')],
];

function Panel({ onSignOut }) {
  const hub = overview.use(), offline = lost.use(), [[page, id, path], setPlace] = useState(place());
  useEvent(window, 'hashchange', () => {
    const next = place();
    if (next[0] !== page) scrollTo(0, 0);
    setPlace(next);
  });
  useEffect(() => {
    let stop, gone = false;
    start().then(end => (gone ? end() : (stop = end)), () => {});
    return () => {
      gone = true;
      stop?.();
    };
  }, []);
  const asking = hub ? waiting(hub).length : 0;
  useEffect(() => {
    if (hub) document.title = asking ? `(${asking}) ${hub.name}` : hub.name;
  }, [hub?.name, asking]);
  if (!hub) return null;
  return html`<header class="bar">
      <a class="brand" href="#/"><img src="/servidor/logo.svg" width="32" height="32" alt="" /><span class="ellipsis">${hub.name}</span></a>
      <nav class="tabs" aria-label=${t('Secciones', 'Sections')}>${pages().map(
        ([key, icon, text]) => html`<a href=${`#/${key}`} aria-current=${key === page ? 'page' : undefined} class=${key === 'ajustes' && 'tab-settings'} aria-label=${key === 'ajustes' ? text : undefined}>
          <${Icon} name=${icon} size="22" /><span>${text}</span>${key === 'equipos' && asking > 0 && html`<b class="count num">${asking}</b>`}</a>`,
      )}</nav>
    </header>
    ${offline && html`<p class="offline" role="alert">${t('Sin conexión con el servidor. Reintentando…', 'Lost connection to the server. Trying again…')}</p>`}
    <main class=${cls('page', `page-${page || 'inicio'}`)}>
      <${Safe} key=${page}>
        ${page === 'almacenes' ? html`<${Stores} hub=${hub} id=${id} path=${path} />`
          : page === 'equipos' ? html`<${Devices} hub=${hub} id=${id} />`
          : page === 'actividad' ? html`<${Activity} hub=${hub} device=${id} />`
          : page === 'ajustes' ? html`<${Settings} hub=${hub} onSignOut=${onSignOut} />`
          : html`<${Home} hub=${hub} />`}
      <//>
    </main>
    <${UploadBar} />`;
}

function App() {
  const [state, setState] = useState(null), [problem, setProblem] = useState('');
  const load = () => get('/api/admin/state').then(setState, error => setProblem(error.message));
  useEffect(() => {
    load();
    whenSignedOut(() => {
      overview.set(null);
      load();
    });
  }, []);
  useEffect(() => {
    if (state) document.title = state.name;
  }, [state]);
  if (!state) return problem && html`<div class="empty tall"><p>${problem}</p></div>`;
  if (!state.configured) return html`<${Setup} ...${state} onDone=${load} />`;
  if (!state.admin) return html`<${Login} ...${state} onDone=${load} />`;
  return html`<${Panel} onSignOut=${async () => {
    await post('/api/admin/logout');
    overview.set(null);
    await load();
  }} />`;
}

mount(html`<${Safe}><${App} /><//><${Toasts} /><${MenuHost} />`);
