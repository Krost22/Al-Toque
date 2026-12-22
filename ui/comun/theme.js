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
    document.documentElement.dataset.theme = chosen === 'auto' ? (dark.matches ? 'dark' : 'light') : chosen;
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
