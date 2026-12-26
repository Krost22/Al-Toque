// Mezclar colores, para el volumen de Chasqui.

const clamp = (v, max = 1) => Math.min(max, Math.max(0, v));

function rgb(hex) {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

const toHex = parts => '#' + parts.map(p => Math.round(clamp(p, 255)).toString(16).padStart(2, '0')).join('');

export function mix(a, b, t) {
  const [x, y] = [rgb(a), rgb(b)];
  return toHex(x.map((v, i) => v + (y[i] - v) * t));
}
