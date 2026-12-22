// Quién muestra estas páginas: Tauri en el escritorio o la actividad de Android. Aquí quedan iguales para todo lo demás.

/** En un teléfono no hay ventanas que mover, ni archivos que arrastrar, ni carpetas que elegir. */
export const phone = 'altoque' in window;

function android() {
  const asked = new Map(), listening = new Map();
  // Si la página se vuelve a cargar, una respuesta atrasada no se confunde con una nueva.
  let last = (Date.now() % 1e6) * 1000;
  window.altoqueAnswer = (id, ok, value) => {
    const [resolve, reject] = asked.get(id) ?? [];
    asked.delete(id);
    (ok ? resolve : reject)?.(value);
  };
  window.altoqueEvent = (name, payload) => listening.get(name)?.forEach(handler => handler({ payload }));
  return {
    core: {
      invoke: (name, given = {}) =>
        new Promise((resolve, reject) => {
          asked.set(++last, [resolve, reject]);
          window.altoque.invoke(last, name, JSON.stringify(given));
        }),
    },
    event: {
      async listen(name, handler) {
        if (!listening.has(name)) listening.set(name, new Set());
        listening.get(name).add(handler);
        return () => listening.get(name).delete(handler);
      },
    },
  };
}

export const { core, event } = phone ? android() : window.__TAURI__;
