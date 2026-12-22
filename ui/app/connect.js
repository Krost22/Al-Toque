// Conectarse con alguien: se elige, los dos comparan un código y listo. Una sola vez por persona.

import { html, t, useEffect, useRef, useState } from '/comun/core.js';
import { Avatar } from '/comun/avatars.js';
import { Chasqui } from '/comun/chasqui.js';
import { Icon } from '/comun/icons.js';
import { Button, Field, Sheet, ask, attempt, copyText } from '/comun/widgets.js';
import { call, me, pairing, pending, people, tell } from './bridge.js';
import { phone } from './host.js';
import { go } from './route.js';
import { Face, nearby } from './who.js';

const WHY = () => ({
  rejected: t('Dijiste que los códigos no coinciden. No se guardó nada.', "You said the codes don't match. Nothing was saved."),
  remoteRejected: t('Del otro lado no confirmaron. No se guardó nada.', "The other side didn't confirm. Nothing was saved."),
  tampered: t('Algo interfirió en la conexión. No se guardó nada.', 'Something interfered with the connection. Nothing was saved.'),
  timeout: t('Se acabó el tiempo para confirmar.', 'Time to confirm ran out.'),
  locked: t('Hubo demasiados intentos. Espera cinco minutos.', 'Too many attempts. Wait five minutes.'),
  notPairing: t('Ese equipo no acepta solicitudes ahora. Pídele que abra Al Toque y toque «Conectar».', "That device isn't accepting requests. Ask them to open Al Toque and tap “Connect”."),
  failed: t('No se pudo llegar a ese equipo. Comprueba que siga encendido y en la misma red.', "That device couldn't be reached. Check it's still on and on the same network."),
});

/** Los dos códigos a comparar. La usan quien pide y quien responde, en el panel o en la esquina. */
export function Compare({ prompt }) {
  const { peerId: peer, name, code, answered } = prompt;
  if (answered) return html`<p class="soft wait-line"><span class="spinner" />${t(`Esperando a que ${name} confirme`, `Waiting for ${name} to confirm`)}</p>`;
  const answer = matches => () => call('answer_pairing', { peer, matches });
  return html`
    <p>${t(`¿A ${name} le sale este mismo número?`, `Does ${name} see this same number?`)}</p>
    <p class="pair-code num">${code}</p>
    <div class="pair-answer">
      <${Button} onClick=${answer(false)}>${t('No', 'No')}<//>
      <${Button} kind="primary" data-focus onClick=${answer(true)}>${t('Sí, es el mismo', "Yes, it's the same")}<//>
    </div>`;
}

/** Desde que se pide hasta que quedan conectados. */
function Pairing({ person, onAgain, onClose }) {
  const mine = me.use(), waiting = pending.use(), prompt = pairing.use().prompts.find(p => p.peerId === person.deviceId);
  const [outcome, setOutcome] = useState(null), alive = useRef(true);
  const begin = async () => {
    setOutcome(null);
    const result = await attempt(() => call('pair', { peer: person.deviceId, keep: !!waiting }));
    if (alive.current) setOutcome(result || 'failed');
  };
  useEffect(() => {
    begin();
    return () => {
      alive.current = false;
      // Cerrar la hoja a la mitad es decir que no.
      const left = pairing.get().prompts.find(p => p.peerId === person.deviceId);
      if (left && !left.answered && !left.outcome) call('answer_pairing', { peer: person.deviceId, matches: false });
    };
  }, []);
  const done = outcome === 'paired', wrong = outcome && !done;
  return html`<div class="pairing">
    <div class="pairing-faces">
      <${Avatar} id=${mine.avatar} color=${mine.color} name=${mine.name} size="76" mood=${done ? 'happy' : wrong ? 'sad' : 'idle'} cheer=${done ? 1 : 0} />
      <i class=${done ? 'tie done' : wrong ? 'tie broken' : 'tie'} />
      <${Face} person=${person} size="76" mood=${done ? 'happy' : wrong ? 'sad' : 'idle'} cheer=${done ? 1 : 0} />
    </div>
    ${done
      ? html`<h2>${t(`Tú y ${person.name} ya están conectados`, `You and ${person.name} are connected`)}</h2>
          <p class="soft">${t('Desde ahora se envían archivos y mensajes sin pedir permiso cada vez.', 'From now on you can send files and messages without asking each time.')}</p>
          <div class="pair-answer"><${Button} onClick=${() => void onClose()}>${t('Listo', 'Done')}<//>
            <${Button} kind="primary" data-focus icon="message" onClick=${() => void (onClose(), go('chat', person.deviceId))}>${t('Escribirle', 'Say hi')}<//></div>`
      : wrong
        ? html`<h2>${t('No se conectaron', "You didn't connect")}</h2><p class="soft">${WHY()[outcome]}</p>
            <div class="pair-answer"><${Button} onClick=${() => void onAgain()}>${t('Volver', 'Back')}<//><${Button} kind="primary" icon="retry" onClick=${() => void begin()}>${t('Reintentar', 'Try again')}<//></div>`
        : prompt
          ? html`<${Compare} prompt=${prompt} />`
          : html`<p class="soft wait-line"><span class="spinner" />${t(`Avisando a ${person.name}`, `Letting ${person.name} know`)}</p>`}
  </div>`;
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
      ? t('Ya es tu compañero.', "You're already connected.")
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
  // Mientras esta hoja está abierta, los demás también pueden pedir conectarse.
  useEffect(() => {
    call('pairing_window', { open: true });
    return () => void call('pairing_window', { open: false });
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
        ? t('No hay nadie ahí. Comprueba que tenga Al Toque abierto y que estén en la misma red.', "There's nobody there. Check they have Al Toque open and you're on the same network.")
        : problem.message);
    }
    setBusy(false);
  };
  if (person) {
    return html`<${Sheet} key="pair" title=${t(`Conectar con ${person.name}`, `Connect with ${person.name}`)} onClose=${onClose}>
      <${Pairing} person=${person} onAgain=${() => setPerson(null)} onClose=${onClose} /><//>`;
  }
  if (asking) {
    return html`<${Sheet} key="asked" title=${t(`${asking.name} quiere conectarse`, `${asking.name} wants to connect`)} onClose=${onClose}>
      <div class="pairing"><${Face} person=${asking} size="76" mood=${asking.outcome === 'paired' ? 'happy' : 'idle'} cheer=${asking.outcome === 'paired' ? 1 : 0} />
        ${asking.outcome ? html`<p>${asking.outcome === 'paired' ? t(`Tú y ${asking.name} ya están conectados.`, `You and ${asking.name} are connected.`) : WHY()[asking.outcome]}</p>
          <${Button} kind="primary" onClick=${() => void onClose()}>${t('Listo', 'Done')}<//>` : html`<${Compare} prompt=${asking} />`}</div><//>`;
  }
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
