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
  const apply = () => {
    const chosen = read();
    const theme = chosen === 'auto' ? (dark.matches ? 'dark' : 'light') : chosen;
    document.documentElement.dataset.theme = theme;
    // En el teléfono, las barras del sistema van del mismo color.
    window.altoque?.theme(theme === 'dark');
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
  };
  apply();
})();
