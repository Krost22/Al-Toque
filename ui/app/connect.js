// Conectarse con alguien: se elige, los dos comparan un código y listo. Una sola vez por persona.

import { html, t, useEffect, useRef, useState } from '/comun/core.js';
import { Avatar } from '/comun/avatars.js';
import { Chasqui } from '/comun/chasqui.js';
import { Icon } from '/comun/icons.js';
import { Button, Field, Sheet, ask, attempt, copyText, toast } from '/comun/widgets.js';
import { call, me, pairing, pending, people, tell } from './bridge.js';
import { phone } from './host.js';
import { go } from './route.js';
import { Face, nearby } from './who.js';

/** Mientras la hoja está abierta, los demás pueden pedir conectarse. Se cierra sola a los dos minutos, así que se renueva. */
const RENEW = 60_000;

/** Pide permiso para que los demás puedan llamar a este equipo. Lo tiene que dar un administrador. */
export async function openFirewall() {
  if (await call('allow_firewall')) toast(t('Listo: el firewall ya deja pasar a Al Toque', 'Done: the firewall now lets Al Toque through'));
  else toast(t('No se cambió nada en el firewall.', 'Nothing was changed in the firewall.'), { kind: 'error' });
}

const WHY = (name, code) => ({
  rejected: t('Dijiste que los códigos no coinciden. No se guardó nada.', "You said the codes don't match. Nothing was saved."),
  remoteRejected: t(`${name} no confirmó el código. No se guardó nada.`, `${name} didn't confirm the code. Nothing was saved.`),
  tampered: t('Algo interfirió en la conexión. No se guardó nada.', 'Something interfered with the connection. Nothing was saved.'),
  timeout: t('Se acabó el tiempo para confirmar.', 'Time to confirm ran out.'),
  locked: t(`Hubo demasiados intentos. Espera cinco minutos o pídele a ${name} que toque «Conectar» junto a tu nombre.`, `Too many attempts. Wait five minutes, or ask ${name} to tap “Connect” next to your name.`),
  declined: t(`${name} dijo que no hace un momento. Si cambia de idea, que toque «Conectar» junto a tu nombre.`, `${name} said no a moment ago. If they change their mind, they can tap “Connect” next to your name.`),
  busy: t(`A ${name} le están llegando muchas solicitudes. Prueba de nuevo en un minuto.`, `${name} is getting a lot of requests. Try again in a minute.`),
  notPairing: t(`${name} no recibe solicitudes ahora. Pídele que abra Al Toque y toque «Conectar» junto a tu nombre.`, `${name} isn't accepting requests right now. Ask them to open Al Toque and tap “Connect” next to your name.`),
  failed: code
    ? t(`No se pudo llegar a su equipo. Pídele a ${name} que toque «Conectar» junto a tu nombre o, si no te ve, que escriba tu código: ${code}`, `Their device couldn't be reached. Ask ${name} to tap “Connect” next to your name or, if they can't see you, to type your code: ${code}`)
    : t(`No se pudo llegar a su equipo. Pídele a ${name} que toque «Conectar» junto a tu nombre: a veces solo funciona en un sentido.`, `Their device couldn't be reached. Ask ${name} to tap “Connect” next to your name: sometimes it only works one way.`),
});

/** Los dos códigos a comparar. La usan quien pide y quien responde, en el panel o en la esquina. */
export function Compare({ prompt }) {
  const { peerId: peer, name, code, answered } = prompt;
  if (answered) return html`<p class="soft wait-line"><span class="spinner" />${t(`Esperando a que ${name} confirme`, `Waiting for ${name} to confirm`)}</p>`;
  const answer = matches => () => call('answer_pairing', { peer, matches });
  return html`
    <p>${t(`¿A ${name} le aparece este mismo número?`, `Does ${name} see this same number?`)}</p>
    <p class="pair-code num">${code}</p>
    <div class="pair-answer">
      <${Button} onClick=${answer(false)}>${t('No', 'No')}<//>
      <${Button} kind="primary" data-focus onClick=${answer(true)}>${t('Sí, es el mismo', "Yes, it's the same")}<//>
    </div>`;
}

/** Desde que se pide hasta que quedan conectados. Si no sale, esta hoja sigue esperando a que lo pida la otra persona. */
function Pairing({ person, onAgain, onClose }) {
  const mine = me.use(), waiting = pending.use(), peer = person.deviceId, { name } = person;
  const { prompts, myCode } = pairing.use(), prompt = prompts.find(p => p.peerId === peer), open = !!people.use().list.find(p => p.deviceId === peer)?.pairing;
  const [outcome, setOutcome] = useState(null), alive = useRef(true);
  const begin = async () => {
    setOutcome(null);
    const result = await attempt(() => call('pair', { peer, keep: !!waiting }));
    if (alive.current) setOutcome(result || 'failed');
  };
  useEffect(() => {
    begin();
    return () => {
      alive.current = false;
      call('leave_pairing', { peer });
    };
  }, []);
  // Lo pidió la otra persona, después de que aquí no saliera o mientras todavía se le buscaba.
  const later = prompt?.outcome;
  useEffect(() => {
    if (later) setOutcome(now => (now || later === 'paired' ? later : now));
  }, [later]);
  // No recibía solicitudes, y acaba de abrir «Conectar».
  useEffect(() => {
    if (open && ['notPairing', 'declined', 'busy'].includes(outcome)) begin();
  }, [open]);
  const live = prompt && !prompt.outcome, done = !live && outcome === 'paired', wrong = !live && outcome && !done;
  return html`<div class="pairing">
    <div class="pairing-faces">
      <${Avatar} id=${mine.avatar} color=${mine.color} name=${mine.name} portrait=${mine.portrait} size="76" mood=${done ? 'happy' : wrong ? 'sad' : 'idle'} cheer=${done ? 1 : 0} />
      <i class=${done ? 'tie done' : wrong ? 'tie broken' : 'tie'} />
      <${Face} person=${person} size="76" mood=${done ? 'happy' : wrong ? 'sad' : 'idle'} cheer=${done ? 1 : 0} />
    </div>
    ${live
      ? html`<${Compare} prompt=${prompt} />`
      : done
        ? html`<h2>${t(`Tú y ${name} ya están conectados`, `You and ${name} are connected`)}</h2>
            <p class="soft">${t('Desde ahora se envían archivos y mensajes sin pedir permiso cada vez.', 'From now on you can send files and messages without asking each time.')}</p>
            <div class="pair-answer"><${Button} onClick=${() => void onClose()}>${t('Listo', 'Done')}<//>
              <${Button} kind="primary" data-focus icon="message" onClick=${() => void (onClose(), go('chat', peer))}>${t('Enviar mensaje', 'Say hi')}<//></div>`
        : wrong
          ? html`<h2>${t('No se conectaron', "You didn't connect")}</h2><p class="soft">${WHY(name, myCode)[outcome]}</p>
              <div class="pair-answer"><${Button} onClick=${() => void onAgain()}>${t('Volver', 'Back')}<//><${Button} kind="primary" icon="retry" onClick=${() => void begin()}>${t('Reintentar', 'Try again')}<//></div>`
          : html`<p class="soft wait-line"><span class="spinner" />${t(`Avisando a ${name}`, `Letting ${name} know`)}</p>`}
  </div>`;
}

/** Alguien lo pidió mientras esta hoja estaba abierta. */
function Asked({ prompt, onClose }) {
  const { peerId: peer, name, outcome } = prompt, done = outcome === 'paired';
  // Cerrarla a la mitad es decir que no.
  useEffect(() => () => void call('leave_pairing', { peer }), []);
  return html`<${Sheet} title=${t(`${name} quiere conectarse`, `${name} wants to connect`)} onClose=${onClose}>
    <div class="pairing"><${Face} person=${prompt} size="76" mood=${done ? 'happy' : outcome ? 'sad' : 'idle'} cheer=${done ? 1 : 0} />
      ${outcome
        ? html`<p>${done ? t(`Tú y ${name} ya están conectados.`, `You and ${name} are connected.`) : WHY(name)[outcome]}</p>
            <${Button} kind="primary" onClick=${() => void onClose()}>${t('Listo', 'Done')}<//>`
        : html`<${Compare} prompt=${prompt} />`}</div><//>`;
}

/** Conectar con alguien de la lista, sin pasar por la hoja. */
export const connectWith = person =>
  ask(close => html`<${Sheet} title=${t(`Conectar con ${person.name}`, `Connect with ${person.name}`)} onClose=${close}>
    <${Pairing} person=${person} onAgain=${close} onClose=${close} /><//>`);

/** A quién lleva ese código o esa dirección, para decidir qué hacer. */
function Found({ found, onPair, onClose }) {
  const waiting = pending.use();
  const send = async () => {
    if (await tell('send_to_found', {})) onClose();
  };
  if (found.hub) {
    return html`<div class="found"><${Icon} name="server" size="30" /><p class="grow"><b>${found.name}</b><br />
        <span class="soft">${t('Es un servidor de Al Toque.', "It's an Al Toque server.")}</span></p>
      <${Button} kind="primary" size="small" onClick=${() => void (onClose(), go('almacenes'))}>${t('Ver', 'Open')}<//></div>`;
  }
  return html`<div class="found">
    <${Face} person=${found} size="44" />
    <p class="grow"><b>${found.name}</b><br /><span class="soft">${found.trusted
      ? t('Ya es tu contacto.', "You're already connected.")
      : found.verified
        ? t('El código coincide con su equipo.', 'The code matches their device.')
        : t(`Por dirección no se puede comprobar quién es. Su código corto es ${found.shortCode}.`, `An address can't prove who it is. Their short code is ${found.shortCode}.`)}</span></p>
    ${waiting && !waiting.text && html`<${Button} size="small" onClick=${send}>${t('Solo enviar', 'Just send')}<//>`}
    ${!found.trusted && html`<${Button} kind="primary" size="small" onClick=${() => void onPair({ ...found, deviceId: found.id })}>${t('Conectar', 'Connect')}<//>`}
  </div>`;
}

export function Connect({ onClose }) {
  const { myCode, addresses, prompts } = pairing.use(), near = nearby(people.use().list);
  const [person, setPerson] = useState(null), [text, setText] = useState(''), [found, setFound] = useState(null), [error, setError] = useState(''), [busy, setBusy] = useState(false);
  useEffect(() => {
    const welcome = () => call('pairing_window', { open: true });
    welcome();
    const again = setInterval(welcome, RENEW);
    return () => {
      clearInterval(again);
      call('pairing_window', { open: false });
    };
  }, []);
  const asking = prompts.find(p => !p.initiator && !p.request);
  const look = async event => {
    event.preventDefault();
    if (!text.trim()) return;
    if (phone) document.activeElement.blur(); // El teclado taparía lo encontrado.
    setBusy(true);
    setError('');
    setFound(null);
    try {
      setFound(await call('find', { text: text.trim() }));
    } catch (problem) {
      setError(problem.code === 'E_UNREACHABLE' || problem.code === 'E_TIMEOUT'
        ? t('No contesta nadie. Comprueba que tenga Al Toque abierto y que estén en la misma red. Si es así, que escriba tu código en su equipo: a veces solo funciona en un sentido.', "Nobody answers. Check they have Al Toque open and you're on the same network. If so, have them type your code on their device: sometimes it only works one way.")
        : problem.message);
    }
    setBusy(false);
  };
  if (person) {
    return html`<${Sheet} key="pair" title=${t(`Conectar con ${person.name}`, `Connect with ${person.name}`)} onClose=${onClose}>
      <${Pairing} person=${person} onAgain=${() => setPerson(null)} onClose=${onClose} /><//>`;
  }
  if (asking) return html`<${Asked} key=${asking.peerId} prompt=${asking} onClose=${onClose} />`;
  return html`<${Sheet} key="list" title=${t('Conectar con alguien', 'Connect with someone')} onClose=${onClose}>
    ${near.length
      ? html`<ul class="near-list">${near.map(
          one => html`<li key=${one.deviceId} class="near"><${Face} person=${one} size="40" /><span class="grow ellipsis"><b>${one.name}</b></span>
            <${Button} kind="primary" size="small" onClick=${() => void setPerson(one)}>${t('Conectar', 'Connect')}<//></li>`,
        )}</ul>`
      : html`<div class="searching"><${Chasqui} state="searching" size="84" />
          <p class="soft">${t('Abre Al Toque en el otro equipo: aparecerá aquí en unos segundos.', "Open Al Toque on the other device: it'll show up here in a few seconds.")}</p></div>`}
    <section class="by-code">
      <form onSubmit=${look}>
        <${Field} label=${t('¿No aparece? Usa su código', "Not here? Use their code")} error=${error}>
          <span class="with-button"><input value=${text} placeholder="K7Q2-9XM4" autocapitalize="characters" enterkeyhint="search" spellcheck="false" onInput=${e => setText(e.currentTarget.value)} />
            <${Button} type="submit" busy=${busy} disabled=${!text.trim()}>${t('Buscar', 'Find')}<//></span><//>
      </form>
      ${found && html`<${Found} found=${found} onPair=${setPerson} onClose=${onClose} />`}
      <p class="soft my-code">${myCode
        ? html`${t('El tuyo es', 'Yours is')} <button type="button" class="copyable num" title=${t('Copiar', 'Copy')} onClick=${() => copyText(myCode, t('Código copiado', 'Code copied'))}>${myCode}</button>${addresses.length > 0 && t(` y tu dirección, ${addresses[0]}`, ` and your address, ${addresses[0]}`)}`
        : t('Sin red o sin recibir, este equipo no tiene código.', 'With no network or not receiving, this device has no code.')}</p>
    </section>
  <//>`;
}
