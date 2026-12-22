// Las páginas del panel: `#/chat/{id}`, `#/almacen/{servidor}/{almacén}/{carpeta…}`, `#/ajustes`…

export const place = () => location.hash.replace(/^#\/?/, '').split('/').filter(Boolean).map(decodeURIComponent);

export function go(...parts) {
  location.hash = `/${parts.filter(Boolean).map(encodeURIComponent).join('/')}`;
}
