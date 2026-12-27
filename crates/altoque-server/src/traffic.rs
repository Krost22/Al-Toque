//! Lo que se está subiendo y bajando. Reiniciar el servidor lo corta, así que una actualización espera a que haya calma.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::body::Body;
use http_body_util::BodyExt;
use parking_lot::Mutex;

#[derive(Default)]
struct State {
    /// La última vez que pasó algo. No se cuentan conexiones: una descarga en pausa puede seguir abierta días.
    moved: Mutex<Option<Instant>>,
    /// Los que ya llegaron enteros y se están terminando de guardar: en un disco lento tarda, y ahí no se mueve nada.
    saving: AtomicUsize,
}

#[derive(Default, Clone)]
pub struct Traffic(Arc<State>);

/// Mientras exista, se está guardando algo.
pub struct Saving(Arc<State>);

impl Traffic {
    /// Pasó un trozo de un archivo.
    pub fn moved(&self) {
        *self.0.moved.lock() = Some(Instant::now());
    }

    pub fn saving(&self) -> Saving {
        self.0.saving.fetch_add(1, Ordering::Relaxed);
        Saving(self.0.clone())
    }

    /// ¿Lleva al menos ese tiempo sin que pase nada?
    pub fn is_calm(&self, during: Duration) -> bool {
        self.0.saving.load(Ordering::Relaxed) == 0 && self.0.moved.lock().is_none_or(|at| at.elapsed() >= during)
    }

    /// El mismo cuerpo, contando lo que va saliendo.
    pub fn count(&self, body: Body) -> Body {
        let traffic = self.clone();
        Body::new(body.map_frame(move |frame| {
            traffic.moved();
            frame
        }))
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        self.0.saving.fetch_sub(1, Ordering::Relaxed);
    }
}
