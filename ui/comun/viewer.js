// Ver un archivo sin descargarlo. Si no se puede mostrar, se ve qué es y se ofrece bajarlo.

import { cls, html, t, useEffect, useLayoutEffect, useRef, useState } from './core.js';
import { ago, bytes } from './format.js';
import { Icon } from './icons.js';
import { extension, kindIcon, kindName, preview } from './kinds.js';
import { Button } from './widgets.js';

const TEXT_LIMIT = 400_000;

function Text({ url }) {
  const [text, setText] = useState(null);
  useEffect(() => {
    const stop = new AbortController();
    // Solo el principio: un registro de 2 GB no cabe en la página.
    fetch(url, { headers: { Range: `bytes=0-${TEXT_LIMIT - 1}` }, signal: stop.signal })
      .then(async r => {
        if (!r.ok) throw new Error();
        const body = await r.text();
        setText(body + (body.length >= TEXT_LIMIT - 4 ? `\n\n${t('… (sigue: descárgalo para verlo entero)', '… (continues: download it to see it all)')}` : ''));
      })
      .catch(e => e.name !== 'AbortError' && setText(false));
    return () => stop.abort();
  }, [url]);
  if (text === false) return html`<p>${t('No se pudo leer.', "It couldn't be read.")}</p>`;
  return text === null ? html`<span class="spinner" />` : html`<pre class="viewer-text" tabindex="0">${text}</pre>`;
}

function Content({ item, url, onFail }) {
  const kind = preview(item.name, item.kind);
  switch (kind) {
    case 'image':
      return html`<img src=${url} alt=${item.name} onError=${onFail} />`;
    case 'video':
      // De un formato que no se conoce puede oírse el sonido y no verse nada.
      return html`<video src=${url} controls autoplay onError=${onFail} onLoadedMetadata=${e => e.currentTarget.videoWidth || onFail()} />`;
    case 'audio':
      return html`<div class="viewer-audio"><${Icon} name="music" size="64" stroke="1.25" /><audio src=${url} controls autoplay onError=${onFail} /></div>`;
    case 'pdf':
      // Si el navegador no trae visor de PDF, el marco quedaría en blanco.
      return navigator.pdfViewerEnabled === false ? null : html`<iframe src=${url} title=${item.name} />`;
    case 'text':
      return html`<${Text} url=${url} />`;
    default:
      return null;
  }
}

/** `items` son los archivos entre los que se puede pasar; `source` sabe dónde están. */
export function Viewer({ items, start, urlOf, onDownload, onClose }) {
  const dialog = useRef(), [at, setAt] = useState(start), [failed, setFailed] = useState('');
  const item = items[at] ?? items.at(-1);
  const go = step => setAt(now => Math.min(items.length - 1, Math.max(0, now + step)));
  useLayoutEffect(() => {
    const element = dialog.current;
    element.showModal();
    window.appTheme.bars(true);
    return () => (element.close(), window.appTheme.bars());
  }, []);
  const keys = event => {
    // Dentro de un video o un texto, las flechas son suyas.
    if (event.target.closest('video, audio, pre')) return;
    if (event.key === 'ArrowLeft') go(-1);
    if (event.key === 'ArrowRight') go(1);
  };
  const content = failed !== item.path && Content({ item, url: urlOf(item), onFail: () => setFailed(item.path) });
  return html`<dialog ref=${dialog} class="viewer" aria-label=${item.name} onKeyDown=${keys} onCancel=${e => (e.preventDefault(), onClose())}>
    <header>
      <div class="grow">
        <h2 class="ellipsis" title=${item.name}>${item.name}</h2>
        <p class="ellipsis">${bytes(item.size)}, ${ago(item.modified)}</p>
      </div>
      ${onDownload && html`<${Button} icon="download" aria-label=${t('Descargar', 'Download')} onClick=${() => onDownload(item)}><span class="wide-only">${t('Descargar', 'Download')}</span><//>`}
      <${Button} icon="close" kind="quiet" aria-label=${t('Cerrar', 'Close')} onClick=${() => void onClose()} />
    </header>
    <div class="viewer-stage" key=${item.path} onClick=${e => e.target === e.currentTarget && onClose()}>
      ${content ||
      html`<div class="viewer-none">
        <span class=${cls('kind-tile', `k-${item.kind}`)}><${Icon} name=${kindIcon(item.kind)} size="44" stroke="1.4" /></span>
        <p>${t('Este archivo no se puede ver aquí.', "This file can't be shown here.")}</p>
        <p class="faint">${kindName(item.kind)}${extension(item.name) && ` (.${extension(item.name)})`}</p>
        ${onDownload && html`<${Button} kind="primary" icon="download" onClick=${() => onDownload(item)}>${t('Descargar', 'Download')}<//>`}
      </div>`}
    </div>
    ${items.length > 1 &&
    html`<button type="button" class="viewer-step back" aria-label=${t('Anterior', 'Previous')} disabled=${at === 0} onClick=${() => go(-1)}>
        <${Icon} name="chevronLeft" size="26" /></button>
      <button type="button" class="viewer-step next" aria-label=${t('Siguiente', 'Next')} disabled=${at >= items.length - 1} onClick=${() => go(1)}>
        <${Icon} name="chevronRight" size="26" /></button>`}
  </dialog>`;
}
