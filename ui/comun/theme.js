// Se carga antes de dibujar nada para que la página no aparezca un instante con los colores equivocados.
(() => {
  const dark = matchMedia('(prefers-color-scheme: dark)');
  const read = () => {
    try {
      return localStorage.getItem('tema') || 'auto';
    } catch {
      return 'auto';
    }
  };
  const root = document.documentElement;
  // En el teléfono las páginas llegan hasta debajo de las barras del sistema, y lo de encima se tiene que leer.
  const bars = (isDark = root.dataset.theme === 'dark') => window.altoque?.theme(isDark);
  const apply = () => {
    const chosen = read();
    root.dataset.theme = chosen === 'auto' ? (dark.matches ? 'dark' : 'light') : chosen;
    bars();
  };
  /** Cuánto tapan esas barras, arriba y abajo. */
  window.altoqueEdges = (top, bottom) => {
    window.appTheme.edges = [top, bottom];
    root.style.setProperty('--edge-top', `${top}px`);
    root.style.setProperty('--edge-bottom', `${bottom}px`);
  };
  dark.addEventListener?.('change', apply);
  addEventListener('storage', apply);
  window.appTheme = {
    get: read,
    set(value) {
      try {
        localStorage.setItem('tema', value);
      } catch {}
      apply();
    },
    bars,
    edges: [0, 0],
  };
  apply();
  if (window.altoque) window.altoqueEdges(...JSON.parse(window.altoque.edges()));
})();
