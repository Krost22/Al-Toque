// Números, tamaños y fechas como los escribe la gente.

import { locale, t } from './core.js';

const number = (value, digits) => value.toLocaleString(locale(), { maximumFractionDigits: digits });

export const count = value => number(value, 0);

/** «1 archivo», «12 archivos». */
export const plural = (value, one, many) => `${count(value)} ${value === 1 ? one : many}`;

export const files = value => plural(value, t('archivo', 'file'), t('archivos', 'files'));

export function bytes(value) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let unit = 0;
  value = Math.max(0, value);
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${number(value, unit === 0 || value >= 100 ? 0 : 1)} ${units[unit]}`;
}

export const speed = value => `${bytes(value)}/s`;

export function duration(seconds) {
  if (seconds < 60) return `${Math.max(1, Math.round(seconds))} s`;
  if (seconds < 3600) return `${Math.round(seconds / 60)} min`;
  const hours = Math.floor(seconds / 3600), minutes = Math.round((seconds % 3600) / 60);
  return minutes ? `${hours} h ${minutes} min` : `${hours} h`;
}

const day = date => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
const daysAgo = date => Math.round((day(new Date()) - day(date)) / 86_400_000);

export const clock = when => new Date(when).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });

/** «ahora», «hace 5 min», «hoy 9:40», «ayer», «12 dic». */
export function ago(when) {
  const date = new Date(when), seconds = (Date.now() - date) / 1000;
  if (seconds < 60) return t('ahora', 'now');
  if (seconds < 3600) return t(`hace ${Math.floor(seconds / 60)} min`, `${Math.floor(seconds / 60)} min ago`);
  return dayName(date) + (daysAgo(date) < 2 ? ` ${clock(date)}` : '');
}

/** El día: «hoy», «ayer» o la fecha. */
export function dayName(when) {
  const date = new Date(when), past = daysAgo(date);
  if (past === 0) return t('hoy', 'today');
  if (past === 1) return t('ayer', 'yesterday');
  const year = date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric';
  return date.toLocaleDateString(locale(), { day: 'numeric', month: 'short', year });
}

export const fullDate = when => new Date(when).toLocaleString(locale(), { dateStyle: 'long', timeStyle: 'short' });

export const capital = text => text.charAt(0).toUpperCase() + text.slice(1);

/** «Ana, Luis y 3 más». `all`: cuántos son en total, si `names` no los trae todos. */
export function some(names, most = 2, all = names.length) {
  if (all <= most + 1 && names.length === all) return new Intl.ListFormat(locale()).format(names);
  const shown = names.slice(0, most), rest = count(all - shown.length);
  return t(`${shown.join(', ')} y ${rest} más`, `${shown.join(', ')} and ${rest} more`);
}
