// La primera vez (nombre y contraseña) y la entrada de siempre.

import { html, t, useState } from '/comun/core.js';
import { Chasqui } from '/comun/chasqui.js';
import { Button, Field } from '/comun/widgets.js';
import { post } from './api.js';

const MIN = 8;

function Form({ title, text, action, onSubmit, children, ready, after, mood = 'idle' }) {
  const [error, setError] = useState(''), [busy, setBusy] = useState(false);
  const submit = async event => {
    event.preventDefault();
    setBusy(true);
    setError('');
    try {
      await onSubmit();
    } catch (problem) {
      setError(problem.message);
      setBusy(false);
    }
  };
  return html`<main class="enter">
    <${Chasqui} state=${error ? 'rejected' : busy ? 'waiting' : mood} size="148" />
    <h1>${title}</h1>
    ${text && html`<p class="soft">${text}</p>`}
    <form onSubmit=${submit}>
      ${children}
      ${error && html`<p class="field-error" role="alert">${error}</p>`}
      <${Button} kind="primary" type="submit" busy=${busy} disabled=${!ready}>${action}<//>
    </form>
    ${after}
  </main>`;
}

export function Setup({ needsCode, onDone }) {
  const [name, setName] = useState(t('Servidor', 'Server')), [password, setPassword] = useState(''), [code, setCode] = useState('');
  const bind = set => e => set(e.currentTarget.value);
  return html`<${Form} mood="attentive" title=${t('Pon en marcha tu servidor', 'Set up your server')}
    text=${t('Quienes tengan Al Toque en esta red lo verán con el nombre que elijas.', 'Everyone with Al Toque on this network will see it with the name you choose.')}
    action=${t('Empezar', 'Start')} ready=${name.trim() && password.length >= MIN && (!needsCode || code.trim())}
    onSubmit=${async () => (await post('/api/admin/setup', { name, password, code }), onDone())}>
    <${Field} label=${t('Nombre', 'Name')}><input value=${name} onInput=${bind(setName)} maxlength="40" autofocus onFocus=${e => e.currentTarget.select()} /><//>
    <${Field} label=${t('Contraseña para administrarlo', 'Password to manage it')} hint=${t(`Al menos ${MIN} caracteres.`, `At least ${MIN} characters.`)}>
      <input type="password" value=${password} onInput=${bind(setPassword)} autocomplete="new-password" /><//>
    ${needsCode &&
    html`<${Field} label=${t('Código del servidor', 'Server code')} hint=${t('Aparece en la ventana del servidor, y en su carpeta de datos como «codigo-inicial.txt».', 'It’s in the server window, and in its data folder as “codigo-inicial.txt”.')}>
      <input value=${code} onInput=${bind(setCode)} autocomplete="off" spellcheck=${false} placeholder="ABCD-2345" /><//>`}
  <//>`;
}

export function Login({ name, onDone }) {
  const [password, setPassword] = useState('');
  return html`<${Form} title=${name} action=${t('Entrar', 'Sign in')} ready=${password}
    after=${html`<a class="soft" href="/">${t('Solo quiero ver los almacenes', 'I just want to see the libraries')}</a>`}
    onSubmit=${async () => (await post('/api/admin/login', { password }), onDone())}>
    <${Field} label=${t('Contraseña', 'Password')}>
      <input type="password" value=${password} onInput=${e => setPassword(e.currentTarget.value)} autocomplete="current-password" autofocus /><//>
  <//>`;
}
