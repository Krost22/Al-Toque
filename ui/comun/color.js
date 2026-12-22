// Tonos derivados de un color, para el volumen de los personajes.

const clamp = (v, max = 1) => Math.min(max, Math.max(0, v));

export function rgb(hex) {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

const toHex = parts => '#' + parts.map(p => Math.round(clamp(p, 255)).toString(16).padStart(2, '0')).join('');

function hsl(hex) {
  const [r, g, b] = rgb(hex).map(v => v / 255);
  const max = Math.max(r, g, b), min = Math.min(r, g, b), l = (max + min) / 2, d = max - min;
  if (d < 1e-9) return [0, 0, l];
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  const h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [h * 60, s, l];
}

function fromHsl(h, s, l) {
  const c = (1 - Math.abs(2 * l - 1)) * s, x = c * (1 - Math.abs(((h / 60) % 2) - 1)), m = l - c / 2;
  const [r, g, b] = [[c, x, 0], [x, c, 0], [0, c, x], [0, x, c], [x, 0, c], [c, 0, x]][Math.floor(h / 60) % 6];
  return toHex([r, g, b].map(v => (v + m) * 255));
}

/** Aclara (o, con un número negativo, oscurece) sumando a la luminosidad. */
export function lighten(hex, amount) {
  const [h, s, l] = hsl(hex);
  return fromHsl(h, s, clamp(l + amount));
}

/** La sombra que cae sobre un fondo: del mismo tono, no gris. */
export function shadowOf(hex) {
  const [h, s, l] = hsl(hex);
  return fromHsl(h, clamp(s + 0.1), l * 0.35);
}

export function mix(a, b, t) {
  const [x, y] = [rgb(a), rgb(b)];
  return toHex(x.map((v, i) => v + (y[i] - v) * t));
}
