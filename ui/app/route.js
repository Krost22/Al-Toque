// Las páginas del panel: `#/chat/{id}`, `#/almacen/{servidor}/{almacén}/{carpeta…}`, `#/ajustes`…

export const place = () => location.hash.replace(/^#\/?/, '').split('/').filter(Boolean).map(decodeURIComponent);

export function go(...parts) {
  location.hash = `/${parts.map(String).filter(Boolean).map(encodeURIComponent).join('/')}`; // Un 0 también es una parte.
}
