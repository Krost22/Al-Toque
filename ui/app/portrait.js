// La foto de perfil: elegirla y encuadrarla.

import { html, t, useEffect, useRef, useState } from '/comun/core.js';
import { Button, Sheet, ask } from '/comun/widgets.js';
import { call } from './bridge.js';

/** Hasta cuánto se puede acercar, y con cuántos píxeles queda como mínimo: con menos se vería borrosa. */
const CLOSEST = 5, FEWEST = 96;
/** Lo que se mueve y se acerca con cada tecla. */
const STEP = 0.05;

const clamp = (value, least, most) => Math.min(most, Math.max(least, value));

/** Elige una imagen, deja encuadrarla y la pone. Dice si se puso; falla si no se puede abrir. */
export async function choosePortrait() {
  const picture = await call('choose_portrait');
  return !!picture && ask(close => html`<${Framing} picture=${picture} onClose=${close} />`);
}

/** Se mueve la foto detrás de un marco fijo, con la forma que tendrá. `x` e `y` son la esquina del cuadro y `side` su lado, en píxeles de la foto. */
function Framing({ picture, onClose }) {
  const { hash, width, height } = picture, whole = Math.min(width, height), least = Math.max(whole / CLOSEST, Math.min(whole, FEWEST));
  const [view, setView] = useState({ x: (width - whole) / 2, y: (height - whole) / 2, side: whole });
  const [problem, setProblem] = useState('');
  const stage = useRef(), frame = useRef(), fingers = useRef(new Map());

  const move = (dx, dy) => setView(({ x, y, side }) => ({ x: clamp(x + dx * side, 0, width - side), y: clamp(y + dy * side, 0, height - side), side }));
  /** Acerca sin mover el punto que se señala: `at` va de 0 a 1 en cada lado del marco. */
  const zoom = (times, at = [0.5, 0.5]) => setView(({ x, y, side }) => {
    const next = clamp(side / times, least, whole);
    return { x: clamp(x + (side - next) * at[0], 0, width - next), y: clamp(y + (side - next) * at[1], 0, height - next), side: next };
  });
  const within = point => {
    const box = frame.current.getBoundingClientRect();
    return [(point.x - box.left) / box.width, (point.y - box.top) / box.height];
  };

  // Con uno se arrastra; con dos, además se acerca.
  const drag = event => {
    const { current: down } = fingers, before = [...down.values()];
    if (!down.has(event.pointerId)) return;
    down.set(event.pointerId, { x: event.clientX, y: event.clientY });
    const after = [...down.values()], box = frame.current.getBoundingClientRect();
    const middle = points => ({ x: points.reduce((sum, p) => sum + p.x, 0) / points.length, y: points.reduce((sum, p) => sum + p.y, 0) / points.length });
    const [from, to] = [middle(before), middle(after)];
    move((from.x - to.x) / box.width, (from.y - to.y) / box.height);
    if (after.length === 2) {
      const apart = ([a, b]) => Math.max(1, Math.hypot(a.x - b.x, a.y - b.y));
      zoom(apart(after) / apart(before), within(to));
    }
  };
  const press = event => {
    if (event.button || fingers.current.size === 2) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    fingers.current.set(event.pointerId, { x: event.clientX, y: event.clientY });
  };
  const lift = event => void fingers.current.delete(event.pointerId);
  const keys = event => {
    const go = { ArrowLeft: [-STEP, 0], ArrowRight: [STEP, 0], ArrowUp: [0, -STEP], ArrowDown: [0, STEP] }[event.key];
    if (go) move(...go);
    else if (event.key === '+' || event.key === '=') zoom(1 + STEP);
    else if (event.key === '-') zoom(1 / (1 + STEP));
    else return;
    event.preventDefault();
  };
  useEffect(() => {
    const element = stage.current;
    const wheel = event => {
      event.preventDefault();
      zoom(Math.exp(-event.deltaY * (event.deltaMode ? 0.05 : 0.0015)), within({ x: event.clientX, y: event.clientY }));
    };
    // Preact lo pondría pasivo, y la hoja se desplazaría a la vez.
    element.addEventListener('wheel', wheel, { passive: false });
    return () => element.removeEventListener('wheel', wheel);
  }, []);

  const save = async () => {
    try {
      await call('set_portrait', { square: { x: Math.round(view.x), y: Math.round(view.y), side: Math.round(view.side) } });
      onClose(true);
    } catch (error) {
      setProblem(error.message);
    }
  };
  const part = value => `${(value / view.side) * 100}%`;
  return html`<${Sheet} title=${t('Encuadra tu foto', 'Frame your photo')} onClose=${() => onClose(false)}>
    <div ref=${stage} class="framing" role="group" tabindex="0" data-focus aria-label=${t('Tu foto: muévela con las flechas y acércala con + y -', 'Your photo: move it with the arrows and zoom with + and -')}
      onKeyDown=${keys} onPointerDown=${press} onPointerMove=${drag} onPointerUp=${lift} onPointerCancel=${lift}>
      <div ref=${frame} class="framing-window">
        <img src=${`/portrait/${hash}`} alt="" draggable="false" style=${{ width: part(width), height: part(height), left: part(-view.x), top: part(-view.y) }} /><i /></div>
    </div>
    ${whole > least && html`<label class="framing-zoom"><span>${t('Acercar', 'Zoom')}</span>
      <input type="range" min="0" max="1" step="0.01" value=${Math.log(whole / view.side) / Math.log(whole / least)} onInput=${e => zoom(view.side / (whole / (whole / least) ** e.currentTarget.valueAsNumber))} /></label>`}
    ${problem && html`<p class="field-error" role="alert">${problem}</p>`}
    <footer class="sheet-actions">
      <${Button} onClick=${() => void onClose(false)}>${t('Cancelar', 'Cancel')}<//>
      <${Button} kind="primary" onClick=${save}>${t('Usar esta foto', 'Use this photo')}<//>
    </footer>
  <//>`;
}
