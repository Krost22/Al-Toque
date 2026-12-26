// Ajustes: cada cambio se guarda al momento. Arriba lo que la mayoría toca; lo demás, plegado.

import { html, t, useEffect, useState } from '/comun/core.js';
import { AVATARS, Avatar } from '/comun/avatars.js';
import { CHARACTERS } from '/comun/characters.js';
import { Icon } from '/comun/icons.js';
import { Button, Choice, Field, Path, Sheet, Switch, ask, confirm, toast } from '/comun/widgets.js';
import { call, hubs, me, people, tell, update } from './bridge.js';
import { PageHead, chooseMode, receiving } from './header.js';
import { phone } from './host.js';
import { join } from './libraries.js';
import { installUpdate } from './notice.js';
import { choosePortrait } from './portrait.js';
import { Tips } from './welcome.js';
import { companions } from './who.js';

const save = change => tell('change_settings', { change });

export function AvatarSheet({ onClose }) {
  const mine = me.use(), [problem, setProblem] = useState('');
  const removePhoto = () => tell('set_portrait', { square: null });
  const choose = avatar => {
    save({ avatar });
    if (mine.portrait) void removePhoto();
    onClose();
  };
  const upload = async () => {
    setProblem('');
    try {
      if (await choosePortrait()) onClose();
    } catch (error) {
      setProblem(error.message);
    }
  };
  return html`<${Sheet} title=${t('Tu foto o tu personaje', 'Your photo or your character')} onClose=${onClose}>
    <div class="own-photo">
      ${mine.portrait && html`<${Avatar} id=${mine.avatar} color=${mine.color} name=${mine.name} portrait=${mine.portrait} size="52" />`}
      <${Button} icon="image" onClick=${upload}>${mine.portrait ? t('Cambiar foto', 'Change photo') : t('Subir una foto', 'Upload a photo')}<//>
      ${mine.portrait && html`<${Button} kind="quiet" onClick=${removePhoto}>${t('Quitar', 'Remove')}<//>`}
      ${problem ? html`<p class="field-error" role="alert">${problem}</p>`
        : html`<p class="hint">${t('Tu foto la ven tus compañeros. Los demás ven tu personaje.', 'Your contacts see your photo. Everyone else sees your character.')}</p>`}
    </div>
    <ul class="avatars">${AVATARS.map(
      id => html`<li key=${id}><button type="button" aria-pressed=${!mine.portrait && id === mine.avatar} aria-label=${CHARACTERS[id]?.name ?? id} onClick=${() => choose(id)}>
        <${Avatar} id=${id} color=${mine.color} name=${mine.name} size="56" /></button></li>`,
    )}</ul>
    <p class="hint">${t('El color sale de la clave de tu equipo: nadie más puede tener el mismo código que tú.', "The color comes from your device's key: nobody else can have your same code.")}</p>
  <//>`;
}

const Group = ({ title, children }) => html`<section class="setting"><h2>${title}</h2>${children}</section>`;

/** Una opción con su valor a la derecha. */
const Row = ({ label, hint, warn, children }) => html`<div class="setting-row"><div class="grow"><span class="switch-label">${label}</span>
  ${hint && html`<span class="hint">${hint}</span>`}${warn && html`<span class="hint warn">${warn}</span>`}</div>${children}</div>`;

const Select = ({ label, value, options, onChange }) => html`<select aria-label=${label} value=${value} onChange=${e => onChange(e.currentTarget.value)}>
  ${options.map(([key, text]) => html`<option key=${key} value=${key}>${text}</option>`)}</select>`;

function You({ mine }) {
  const [name, setName] = useState(mine.name), [picking, setPicking] = useState(false);
  useEffect(() => setName(mine.name), [mine.name]);
  const commit = () => (name.trim() && name.trim() !== mine.name ? save({ name }) : setName(mine.name));
  return html`<section class="setting you">
    <button type="button" class="avatar-button" aria-label=${t('Cambiar tu avatar', 'Change your avatar')} onClick=${() => setPicking(true)}>
      <${Avatar} id=${mine.avatar} color=${mine.color} name=${mine.name} portrait=${mine.portrait} size="68" /><i><${Icon} name="pencil" size="14" /></i></button>
    <${Field} label=${t('Tu nombre', 'Your name')} hint=${t(`Tu código corto es ${mine.shortCode}.`, `Your short code is ${mine.shortCode}.`)}>
      <input value=${name} maxlength="32" onInput=${e => setName(e.currentTarget.value)} onBlur=${commit} onKeyDown=${e => e.key === 'Enter' && e.currentTarget.blur()} /><//>
    ${picking && html`<${AvatarSheet} onClose=${() => setPicking(false)} />`}
  </section>`;
}

function Receive({ mine }) {
  const { settings } = mine;
  return html`<${Group} title=${t('Recibir', 'Receiving')}>
    <${Row} label=${t('Quién te puede enviar', 'Who can send to you')} hint=${receiving(mine)[1]}>
      <${Button} size="small" onClick=${e => void chooseMode(e.currentTarget, mine)}>${t('Cambiar', 'Change')}<//><//>
    <${Row} label=${t('Dónde se guarda', 'Where it goes')} hint=${phone ? t('En Descargas, en la carpeta Al Toque', 'In Downloads, in the Al Toque folder') : html`<${Path} path=${settings.receiveFolder} />`}
      warn=${!settings.folderKeepsOrigin && t('Este disco no guarda la marca de origen (es FAT32 o exFAT): Windows no te avisará al abrir un programa recibido.', "This drive can't keep the origin mark (it's FAT32 or exFAT): Windows won't warn you when opening a received program.")}>
      <${Button} size="small" kind="quiet" icon="folder" aria-label=${t('Abrir la carpeta', 'Open the folder')} onClick=${() => tell('open_receive_folder')} />
      ${!phone && html`<${Button} size="small" onClick=${() => tell('choose_receive_folder')}>${t('Cambiar', 'Change')}<//>`}<//>
    <${Row} label=${t('Si ya tienes uno con ese nombre', 'If you already have one with that name')}>
      <${Select} label=${t('Si ya tienes uno con ese nombre', 'If you already have one with that name')} value=${settings.conflictPolicy} onChange=${conflictPolicy => save({ conflictPolicy })}
        options=${[['Rename', t('Guardar los dos', 'Keep both')], ['Replace', t('Reemplazarlo', 'Replace it')], ['Skip', t('No guardar el nuevo', 'Skip the new one')]]} /><//>
  <//>`;
}

function CopySend({ mine }) {
  const { settings, shortcut } = mine, team = companions(people.use().list);
  const why = {
    used: t('Otro programa ya usa este atajo. Ciérralo o cámbiale el suyo.', "Another program already uses this shortcut. Close it or change its shortcut."),
    unsupported: t('Aquí el sistema no deja usar atajos globales. El botón al copiar sí funciona.', "The system doesn't allow global shortcuts here. The button on copy still works."),
  }[shortcut.problem];
  return html`<${Group} title=${t('Copiar y enviar', 'Copy and send')}>
    <${Switch} checked=${settings.copySendEnabled} onChange=${copySendEnabled => save({ copySendEnabled })} label=${t(`Enviar lo copiado con ${shortcut.keys}`, `Send what you copy with ${shortcut.keys}`)}
      hint=${why ?? t('Copia un texto, una imagen o archivos en cualquier programa y pulsa el atajo.', 'Copy text, an image or files in any program and press the shortcut.')} />
    ${settings.copySendEnabled && html`
      <${Switch} checked=${settings.copySendOffer} onChange=${copySendOffer => save({ copySendOffer })} label=${t('Mostrar un botón cada vez que copio', 'Show a button whenever I copy')}
        hint=${t('Aparece unos segundos en la esquina. No mira lo que copian los gestores de contraseñas.', "It shows for a few seconds in the corner. It doesn't look at what password managers copy.")} />
      <${Row} label=${t('A quién', 'Who to')}><${Select} label=${t('A quién', 'Who to')} value=${settings.copySendTarget ?? ''} onChange=${copySendTarget => save({ copySendTarget })}
        options=${[['', t('Preguntar cada vez', 'Ask each time')], ...team.map(p => [p.deviceId, p.name])]} /><//>`}
  <//>`;
}

function Look({ mine }) {
  const { settings } = mine, [theme, setTheme] = useState(window.appTheme.get());
  return html`<${Group} title=${t('Apariencia', 'Appearance')}>
    <${Row} label=${t('Tema', 'Theme')}><${Choice} label=${t('Tema', 'Theme')} value=${theme} onChange=${value => (window.appTheme.set(value), setTheme(value))}
      options=${[['auto', t('Como el sistema', 'Like the system'), 'monitor'], ['light', t('Claro', 'Light'), 'sun'], ['dark', t('Oscuro', 'Dark'), 'moon']]} /><//>
    <${Row} label=${t('Idioma', 'Language')}><${Select} label=${t('Idioma', 'Language')} value=${settings.language} onChange=${language => save({ language })}
      options=${[['auto', t('Como el sistema', 'Like the system')], ['es', 'Español'], ['en', 'English']]} /><//>
    <${Row} label=${t('Animaciones', 'Animations')}><${Select} label=${t('Animaciones', 'Animations')} value=${settings.animationMode} onChange=${animationMode => save({ animationMode })}
      options=${[['system', t('Como el sistema', 'Like the system')], ['full', t('Todas', 'All')], ['reduced', t('Las justas', 'Fewer')]]} /><//>
    ${!phone && html`<${Switch} checked=${settings.sounds} onChange=${sounds => save({ sounds })} label=${t('Sonidos', 'Sounds')} />`}
  <//>`;
}

const Phone = ({ mine }) => html`<${Group} title=${t('Este teléfono', 'This phone')}>
  <${Switch} checked=${mine.settings.keepConnected} onChange=${keepConnected => save({ keepConnected })} label=${t('Mantener conectado', 'Stay connected')}
    hint=${t('Recibes mensajes y archivos aunque cierres la app. Deja un aviso fijo y gasta algo más de batería.', 'You get messages and files even with the app closed. It keeps a notification and uses a bit more battery.')} />
<//>`;

function System({ mine }) {
  const { settings, platform } = mine, windows = platform === 'windows';
  return html`<${Group} title=${windows ? 'Windows' : t('Este equipo', 'This device')}>
    <${Switch} checked=${settings.startWithSystem} onChange=${startWithSystem => save({ startWithSystem })} label=${windows ? t('Abrir al iniciar Windows', 'Open when Windows starts') : t('Abrir al iniciar la sesión', 'Open at login')}
      hint=${t('Así recibes aunque no lo hayas abierto.', "So you receive even if you haven't opened it.")} />
    ${windows && html`<${Switch} checked=${settings.shellIntegration} onChange=${shellIntegration => save({ shellIntegration })} label=${t('Enviar con el clic derecho', 'Send with a right-click')}
      hint=${t('En Windows 11 está en «Mostrar más opciones» (Mayús + F10).', 'On Windows 11 it is under “Show more options” (Shift + F10).')} />`}
    <${Switch} checked=${settings.keepOnTop} onChange=${keepOnTop => save({ keepOnTop })} label=${t('El panel siempre encima', 'Keep the panel on top')} />
  <//>`;
}

function Network({ mine }) {
  const { settings, platform } = mine;
  const firewall = async () => {
    if (await call('allow_firewall')) toast(t('Listo: el firewall ya deja pasar a Al Toque', 'Done: the firewall now lets Al Toque through'));
    else toast(t('No se cambió nada en el firewall.', "Nothing was changed in the firewall."), { kind: 'error' });
  };
  return html`<${Group} title=${t('Red', 'Network')}>
    <${Switch} checked=${settings.visibleNearby} onChange=${visibleNearby => save({ visibleNearby })} label=${t('Que me vean los equipos cercanos', 'Let nearby devices see me')}
      hint=${t('Ven tu nombre y tu avatar para pedirte conectar. No pueden enviarte nada sin eso.', "They see your name and avatar so they can ask to connect. They can't send you anything without that.")} />
    <${Switch} checked=${settings.excludeVirtualAdapters} onChange=${excludeVirtualAdapters => save({ excludeVirtualAdapters })} label=${t('No usar VPN ni redes virtuales', "Don't use VPNs or virtual networks")} />
    ${platform === 'windows' && html`
      <${Switch} checked=${settings.allowPublicNetworks} onChange=${allowPublicNetworks => save({ allowPublicNetworks })} label=${t('Recibir también en redes públicas', 'Also receive on public networks')}
        hint=${t('Solo si confías en ellas. Es mejor marcar tu red como privada en Windows.', "Only if you trust them. It's better to mark your network as private in Windows.")} />
      <${Row} label=${t('Firewall de Windows', 'Windows firewall')} hint=${t('Si los demás no te encuentran, o te ven pero no logran conectarse ni enviarte nada, dale permiso. Se pide una sola vez.', "If others can't find you, or they see you but can't connect or send you anything, allow it. You're asked only once.")}>
        <${Button} size="small" icon="shield" onClick=${firewall}>${t('Permitir', 'Allow')}<//><//>`}
  <//>`;
}

function Server() {
  const list = hubs.use();
  if (!list.length) return null;
  return html`<${Group} title=${t('Servidor de tu red', "Your network's server")}>${list.map(hub => {
    const state = hub.membership === 'member'
      ? hub.online ? t('Estás unido. Quien lo administra ve qué envías, a quién y cuánto pesa, nunca el contenido.', 'You joined. Its admin sees what you send, to whom and how big it is, never the content.') : t('Estás unido, pero ahora no se ve en esta red.', "You joined, but it can't be seen on this network right now.")
      : hub.membership === 'pending' ? t(`Falta que te acepten. Tu número es ${hub.code}.`, `Waiting to be accepted. Your number is ${hub.code}.`) : t('No estás unido.', "You haven't joined.");
    const leave = async () => {
      const sure = await confirm({ title: t(`¿Salir de ${hub.name}?`, `Leave ${hub.name}?`), text: t('Dejarás de ver los almacenes para miembros y quien lo administra dejará de ver tus envíos.', "You'll stop seeing the members' libraries and its admin will stop seeing your transfers."), action: t('Salir', 'Leave') });
      if (sure) tell('hub_leave');
    };
    return html`<${Row} key=${hub.id} label=${hub.name} hint=${state}>
      ${hub.membership === 'guest' ? hub.online && html`<${Button} size="small" onClick=${() => join(hub)}>${t('Unirme', 'Join')}<//>` : html`<${Button} size="small" onClick=${leave}>${t('Salir', 'Leave')}<//>`}<//>`;
  })}<//>`;
}

function Version({ mine }) {
  const { state, version, percent, byHand } = update.use();
  const text = {
    checking: t('Buscando versiones nuevas…', 'Looking for new versions…'),
    current: t('Es la última versión.', "It's the latest version."),
    available: byHand ? t(`Ya salió la ${version}. Esta copia se cambia a mano: descárgala e instálala encima.`, `${version} is out. This copy is updated by hand: download it and install it over this one.`)
      : t(`Ya salió la ${version}.`, `${version} is out.`),
    downloading: percent ? t(`Descargando la ${version}: ${percent} %`, `Downloading ${version}: ${percent}%`) : t(`Descargando la ${version}…`, `Downloading ${version}…`),
    ready: phone ? t(`La ${version} está lista para instalarse.`, `${version} is ready to install.`) : t(`La ${version} está lista: se instala al reiniciar o al salir.`, `${version} is ready: it installs on restart or on quit.`),
    failed: t('No se pudo comprobar. Revisa la conexión a internet.', "Couldn't check. Check your internet connection."),
  }[state];
  return html`<${Group} title=${t('Versión', 'Version')}>
    <${Row} label=${`Al Toque ${mine.version}`} hint=${text}>
      ${state === 'ready' ? html`<${Button} size="small" kind="primary" onClick=${installUpdate}>${phone ? t('Instalar', 'Install') : t('Reiniciar', 'Restart')}<//>`
        : state === 'available' ? html`<${Button} size="small" kind="primary" onClick=${installUpdate}>${byHand ? t('Descargar', 'Download') : t('Actualizar', 'Update')}<//>`
        : html`<${Button} size="small" busy=${state === 'checking' || state === 'downloading'} onClick=${() => void call('check_update')}>${t('Buscar', 'Check')}<//>`}<//>
    <${Switch} checked=${mine.settings.autoUpdate} onChange=${autoUpdate => save({ autoUpdate })} label=${t('Actualizar solo', 'Update by itself')}
      hint=${phone ? t('Descarga las versiones nuevas y te avisa para instalarlas.', 'Downloads new versions and tells you when to install them.') : t('Descarga las versiones nuevas y las instala al salir.', 'Downloads new versions and installs them on quit.')} />
  <//>`;
}

async function reset() {
  const sure = await confirm({
    title: t('¿Crear una identidad nueva?', 'Create a new identity?'),
    text: t('Este equipo dejará de ser reconocido por tus compañeros: tendrás que conectarte otra vez con cada uno. Al Toque se reiniciará.', "Your contacts will stop recognizing this device: you'll have to connect with each one again. Al Toque will restart."),
    action: t('Crear y reiniciar', 'Create and restart'),
  });
  if (sure) tell('reset_identity');
}

async function quit() {
  const sure = !(await call('is_busy')) || (await confirm({ title: t('Hay envíos en curso', 'Transfers in progress'), text: t('Si sales ahora, se cortan.', "If you quit now they'll be cut off."), action: t('Salir igual', 'Quit anyway') }));
  if (sure) call('quit');
}

export function Settings() {
  const mine = me.use();
  const tips = () => ask(close => html`<${Sheet} title=${t('Así se usa', 'How it works')} onClose=${close}><${Tips} /><//>`);
  return html`<${PageHead} title=${t('Ajustes', 'Settings')} />
    <main class="scroll settings">
      <${You} mine=${mine} />
      <${Receive} mine=${mine} />
      <${Server} />
      ${!phone && html`<${CopySend} mine=${mine} />`}
      <${Look} mine=${mine} />
      <${phone ? Phone : System} mine=${mine} />
      <details class="more-settings"><summary>${t('Red e identidad', 'Network and identity')}<${Icon} name="chevronDown" size="16" /></summary>
        <${Network} mine=${mine} />
        <${Group} title=${t('Identidad de este equipo', "This device's identity")}>
          <${Row} label=${mine.shortCode} hint=${t('Con esto te reconocen tus compañeros. Una nueva solo hace falta si crees que alguien copió la tuya.', 'This is how your contacts recognize you. You only need a new one if you think someone copied yours.')}>
            <${Button} size="small" kind="danger" onClick=${() => void reset()}>${t('Crear otra', 'Create another')}<//><//>
        <//>
      </details>
      <${Version} mine=${mine} />
      <footer class="settings-foot">
        <${Button} icon="help" onClick=${() => void tips()}>${t('Cómo se usa', 'How it works')}<//>
        ${!phone && html`<${Button} icon="power" onClick=${() => void quit()}>${t('Salir de Al Toque', 'Quit Al Toque')}<//>`}
      </footer>
      <p class="credits hint"><a href="https://github.com/Krost22/Al-Toque" onClick=${e => (e.preventDefault(), tell('open_link', { url: e.currentTarget.href }))}>Al Toque</a>, KrostGames</p>
    </main>`;
}
