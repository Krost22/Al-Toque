// Las familias de archivos: su nombre, su icono y su color. Las decide el servidor (o la app); aquí solo se muestran.

import { t } from './core.js';

export const FAMILIES = ['document', 'image', 'video', 'audio', 'archive', 'program', 'other'];

export const kindName = kind =>
  ({
    document: t('Documentos', 'Documents'),
    image: t('Imágenes', 'Images'),
    video: t('Videos', 'Videos'),
    audio: t('Audio', 'Audio'),
    archive: t('Comprimidos', 'Archives'),
    program: t('Programas', 'Programs'),
    other: t('Otros', 'Other'),
  })[kind];

export const kindIcon = kind =>
  ({ document: 'fileText', image: 'image', video: 'video', audio: 'music', archive: 'archive', program: 'program', folder: 'folder' })[kind] || 'file';

export const extension = name => (name.includes('.') ? name.slice(name.lastIndexOf('.') + 1).toLowerCase() : '');

/** Qué se puede mostrar sin descargarlo. */
export function preview(name, kind) {
  const ext = extension(name);
  if (kind === 'image' && !['heic', 'heif', 'tif', 'tiff', 'psd', 'raw', 'cr2', 'nef', 'dng', 'ai'].includes(ext)) return 'image';
  if (kind === 'video' && ['mp4', 'm4v', 'webm', 'mov', 'mkv'].includes(ext)) return 'video';
  if (kind === 'audio' && !['wma', 'aiff', 'mid'].includes(ext)) return 'audio';
  if (ext === 'pdf') return 'pdf';
  if (['txt', 'md', 'csv', 'tsv', 'json', 'xml', 'log', 'yml', 'yaml', 'toml', 'ini', 'srt', 'html', 'htm', 'css'].includes(ext)) return 'text';
  return null;
}
