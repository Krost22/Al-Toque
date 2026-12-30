// Ajustes: cada cambio se guarda al momento.

import { html, t, useEffect, useState } from '/comun/core.js';
import { bytes } from '/comun/format.js';
import { Icon } from '/comun/icons.js';
import { FAMILIES, kindIcon, kindName } from '/comun/kinds.js';
import { Button, Choice, Field, Sheet, Switch, ask, attempt, confirm, copyText, toast } from '/comun/widgets.js';
import { post } from './api.js';
import { overview } from './state.js';

/** Se ve el cambio enseguida; si el servidor no lo acepta, vuelve atrás. */
async function save(change) {
  const before = overview.get();
  overview.set({ ...before, name: change.name ?? before.name, settings: { ...before.settings, ...change }, rules: change.rules ?? before.rules });
  if (!(await attempt(() => post('/api/admin/settings', change)))) overview.set(before);
}

function Section({ title, hint, children }) {
  return html`<section class="setting"><div class="setting-head"><h2>${title}</h2>${hint && html`<p class="soft">${hint}</p>`}</div><div class="setting-body">${children}</div></section>`;
}

/** Un campo que se guarda al salir de él o con Intro. */
function Saved({ label, hint, value, onSave, ...rest }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const commit = () => text !== value && onSave(text);
  return html`<${Field} label=${label} hint=${hint}><input value=${text} onInput=${e => setText(e.currentTarget.value)} onBlur=${commit}
    onKeyDown=${e => e.key === 'Enter' && e.currentTarget.blur()} ...${rest} /><//>`;
}

function PasswordSheet({ close }) {
  const [current, setCurrent] = useState(''), [next, setNext] = useState(''), [error, setError] = useState(''), [busy, setBusy] = useState(false);
  const submit = async event => {
    event.preventDefault();
    setBusy(true);
    try {
      await post('/api/admin/password', { current, next });
      close();
      toast(t('Contraseña cambiada. En los demás navegadores habrá que entrar de nuevo.', 'Password changed. Other browsers will have to sign in again.'));
    } catch (problem) {
      setError(problem.message);
      setBusy(false);
    }
  };
  return html`<${Sheet} title=${t('Cambiar la contraseña', 'Change the password')} onClose=${close}><form onSubmit=${submit}>
    <${Field} label=${t('Contraseña actual', 'Current one')}><input type="password" data-focus value=${current} onInput=${e => setCurrent(e.currentTarget.value)} autocomplete="current-password" /><//>
    <${Field} label=${t('Contraseña nueva', 'New one')} hint=${t('Al menos 8 caracteres.', 'At least 8 characters.')} error=${error}><input type="password" value=${next} onInput=${e => setNext(e.currentTarget.value)} autocomplete="new-password" /><//>
    <footer class="sheet-actions"><${Button} onClick=${() => void close()}>${t('Cancelar', 'Cancel')}<//>
      <${Button} kind="primary" type="submit" busy=${busy} disabled=${!current || next.length < 8}>${t('Cambiar', 'Change')}<//></footer>
  </form><//>`;
}

const GB = 1_073_741_824;

function Rules({ rules }) {
  const set = change => save({ rules: { ...rules, ...change } });
  const blocked = new Set(rules.blockedKinds);
  const toggle = kind => {
    if (!blocked.delete(kind)) blocked.add(kind);
    set({ blockedKinds: [...blocked] });
  };
  return html`<${Section} title=${t('Reglas', 'Rules')} hint=${t('Las cumplen los equipos unidos, al enviar y al recibir.', 'Joined devices follow them, when sending and receiving.')}>
    <${Switch} label=${t('Enviar solo entre equipos unidos', 'Send only between joined devices')} hint=${t('Nadie de fuera del servidor puede enviarles ni recibir de ellos.', 'Nobody outside the server can send to them or receive from them.')}
      checked=${rules.membersOnly} onChange=${membersOnly => set({ membersOnly })} />
    <${Switch} label=${t('Pedir permiso siempre a los desconocidos', 'Always ask before receiving from strangers')} hint=${t('Nadie puede dejar su equipo abierto para recibir de cualquiera.', 'Nobody can leave their device open to receive from anyone.')}
      checked=${rules.noEveryone} onChange=${noEveryone => set({ noEveryone })} />
    <div class="field"><span class="field-label">${t('No dejar enviar', "Don't allow sending")}</span>
      <div class="chips">${FAMILIES.filter(k => k !== 'other').map(
        kind => html`<button type="button" class="chip" aria-pressed=${blocked.has(kind)} onClick=${() => toggle(kind)}><${Icon} name=${kindIcon(kind)} size="16" />${kindName(kind)}</button>`,
      )}</div></div>
    <${Saved} label=${t('Tampoco estas extensiones', 'Nor these extensions')} hint=${t('Separadas por comas, como iso, torrent.', 'Separated by commas, like iso, torrent.')} value=${rules.blockedExtensions.join(', ')} autocapitalize="off" spellcheck=${false}
      onSave=${text => set({ blockedExtensions: text.split(/[\s,;]+/).map(e => e.replace(/^[*.]+/, '')).filter(Boolean) })} />
    <div class="field"><span class="field-label">${t('Tamaño máximo de un envío', 'Largest transfer allowed')}</span>
      <${Choice} label=${t('Tamaño máximo', 'Largest size')} value=${rules.maxBytes ?? 0} onChange=${v => set({ maxBytes: v || null })}
        options=${[[0, t('Sin límite', 'No limit')], [GB / 2, '512 MB'], [2 * GB, '2 GB'], [10 * GB, '10 GB'], ...(rules.maxBytes && ![GB / 2, 2 * GB, 10 * GB].includes(rules.maxBytes) ? [[rules.maxBytes, bytes(rules.maxBytes)]] : [])]} /></div>
  <//>`;
}

function Updates({ hub }) {
  const { update, settings } = hub, [checked, setChecked] = useState(false);
  const install = async () => {
    try {
      await post('/api/admin/update');
    } catch (problem) {
      if (problem.code !== 'inUse') throw problem;
      const sure = await confirm({
        title: t('Hay archivos en camino', 'Files are on their way'),
        text: t('Al instalarla se reinicia el servidor y se corta lo que alguien esté subiendo o bajando con el navegador.', 'Installing it restarts the server and cuts off whatever someone is uploading or downloading in a browser.'),
        action: t('Instalar igual', 'Install anyway'),
      });
      if (sure) await post('/api/admin/update', { force: true });
    }
  };
  const check = async () => {
    await attempt(install);
    setChecked(true);
  };
  return html`<${Section} title=${t('Actualizaciones', 'Updates')}>
    <p class="setting-line"><span class="grow">${
      update.busy ? t(`Instalando la ${update.available ?? ''}…`, `Installing ${update.available ?? ''}…`)
      : update.available ? t(`Hay una versión nueva: la ${update.available}`, `There's a new version: ${update.available}`)
      : update.failed ? t('No se pudo buscar una versión nueva. ¿Tiene internet el servidor?', "Couldn't look for a new version. Does the server have internet?")
      : checked ? t(`Estás al día con la ${hub.version}`, `You're up to date with ${hub.version}`)
      : t(`Versión ${hub.version}`, `Version ${hub.version}`)}</span>
      <${Button} size="small" busy=${update.busy} onClick=${check}>${update.canInstall ? t('Instalar ahora', 'Install now') : t('Buscar', 'Check')}<//></p>
    <${Switch} label=${t('Actualizar el servidor automáticamente', 'Update the server automatically')} hint=${t('De madrugada o cuando no haya nadie conectado, sin cortar nada a medias.', 'At night or when nobody is connected, without cutting anything off.')} checked=${settings.autoUpdate} onChange=${autoUpdate => save({ autoUpdate })} />
    <${Switch} label=${t('Distribuir las actualizaciones de Al Toque', 'Hand out Al Toque updates')} hint=${t('Se descargan una sola vez de internet y los equipos unidos las toman del servidor.', 'They are downloaded once from the internet and joined devices get them from the server.')}
      checked=${settings.shareUpdates} onChange=${shareUpdates => save({ shareUpdates })} />
  <//>`;
}

export function Settings({ hub, onSignOut }) {
  const { settings } = hub;
  const [theme, setTheme] = useState(window.appTheme.get());
  return html`<h1>${t('Ajustes', 'Settings')}</h1>
    <${Section} title=${t('Este servidor', 'This server')}>
      <${Saved} label=${t('Nombre', 'Name')} hint=${t('Así lo ven los demás en la app.', 'How others see it in the app.')} value=${hub.name} maxlength="40" onSave=${name => save({ name })} />
      <div class="field"><span class="field-label">${t('Dirección', 'Address')}</span>
        <div class="copyables">${hub.addresses.length ? hub.addresses.map(a => html`<button type="button" class="copyable num" onClick=${() => copyText(a)}>${a}</button>`) : html`<span class="soft">${t('Sin red', 'No network')}</span>`}</div>
        <span class="hint">${t('Para abrir los almacenes en un navegador.', 'To open the libraries in a browser.')}</span></div>
      ${hub.code &&
      html`<div class="field"><span class="field-label">${t('Código para la app', 'Code for the app')}</span>
        <div class="copyables"><button type="button" class="copyable num" onClick=${() => copyText(hub.code)}>${hub.code}</button></div>
        <span class="hint">${t('Escríbelo en Al Toque si el servidor no aparece solo.', "Type it in Al Toque if the server doesn't show up by itself.")}</span></div>`}
    <//>
    <${Section} title=${t('Quién puede entrar', 'Who can get in')}>
      <${Switch} label=${t('Aceptar equipos sin preguntar', 'Accept devices without asking')} hint=${t('Cualquiera de esta red podrá unirse. Útil para sumar a muchos de una vez.', 'Anyone on this network can join. Handy for adding many at once.')} checked=${settings.autoAccept} onChange=${autoAccept => save({ autoAccept })} />
      <${Switch} label=${t('Ver los almacenes desde el navegador', 'Open libraries from a browser')} hint=${t('Para quien no tenga la app. Los que son solo para equipos unidos siguen sin verse.', "For people without the app. Libraries for joined devices still won't show.")} checked=${settings.browserAccess} onChange=${browserAccess => save({ browserAccess })} />
    <//>
    <${Rules} rules=${hub.rules} />
    <${Updates} hub=${hub} />
    <${Section} title=${t('Actividad', 'Activity')} hint=${t('Se guarda quién envió qué, a quién, cuándo y cuánto pesaba. Nunca el contenido.', 'It keeps who sent what, to whom, when and how big. Never the contents.')}>
      <div class="field"><span class="field-label">${t('Guardarla durante', 'Keep it for')}</span>
        <${Choice} label=${t('Guardarla durante', 'Keep it for')} value=${settings.keepDays} onChange=${keepDays => save({ keepDays })}
          options=${[...new Set([30, 90, 365, settings.keepDays])].sort((a, b) => a - b).map(d => [d, d === 365 ? t('Un año', 'A year') : t(`${d} días`, `${d} days`)])} /></div>
    <//>
    <${Section} title=${t('Este panel', 'This panel')}>
      <div class="field"><span class="field-label">${t('Colores', 'Colors')}</span>
        <${Choice} label=${t('Colores', 'Colors')} value=${theme} onChange=${v => (window.appTheme.set(v), setTheme(v))} options=${[['auto', t('Como el sistema', 'System')], ['light', t('Claro', 'Light')], ['dark', t('Oscuro', 'Dark')]]} /></div>
      <div class="setting-buttons">
        <${Button} icon="key" onClick=${() => void ask(close => html`<${PasswordSheet} close=${() => close()} />`)}>${t('Cambiar la contraseña', 'Change the password')}<//>
        <a class="btn" href="/api/admin/log" target="_blank"><${Icon} name="fileText" />${t('Ver el registro', 'See the log')}</a>
        <${Button} icon="logout" onClick=${onSignOut}>${t('Salir', 'Sign out')}<//>
      </div>
    <//>`;
}
