//! Lo que hay en el disco, averiguado aparte: una carpeta de red apagada tarda segundos en contestar que no está, y ninguna
//! ventana puede quedarse esperándola.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use altoque_core::transfer::origin;
use parking_lot::Mutex;

use crate::session::Session;
use crate::state::Topic;

#[derive(Default)]
pub(crate) struct Places {
    there: Mutex<Known>,
    /// La última carpeta por la que se preguntó si guarda la marca de origen, y la respuesta cuando se sabe.
    origin: Mutex<Option<(PathBuf, Option<bool>)>>,
}

#[derive(Default)]
struct Known {
    answers: HashMap<PathBuf, bool>,
    /// Ya hay quien está mirando.
    looking: bool,
}

impl Session {
    /// ¿Sigue cada cosa en su lugar? Contesta lo último que se supo (de lo que no se sabe nada, que sí) y vuelve a mirar aparte: si
    /// algo cambió, avisa.
    pub(crate) fn are_there(self: &Arc<Self>, paths: Vec<PathBuf>) -> impl Fn(&Path) -> bool + use<> {
        let mut known = self.places.there.lock();
        let answers: HashMap<_, _> = paths.iter().filter_map(|p| Some((p.clone(), *known.answers.get(p)?))).collect();
        if !paths.is_empty() && !std::mem::replace(&mut known.looking, true) {
            let session = self.clone();
            self.agent.shared.runtime.spawn_blocking(move || session.look_for(paths));
        }
        move |path| answers.get(path).copied().unwrap_or(true)
    }

    fn look_for(&self, paths: Vec<PathBuf>) {
        let mut folders = BTreeMap::<_, Vec<_>>::new();
        for path in paths {
            folders.entry(path.parent().map(Path::to_path_buf)).or_default().push(path);
        }
        for (folder, paths) in folders {
            // Si la carpeta no contesta, no hace falta esperar otro tanto por cada archivo.
            let reachable = folder.is_none_or(|f| f.exists());
            let found: Vec<_> = paths.into_iter().map(|p| (reachable && p.exists(), p)).collect();
            let mut known = self.places.there.lock();
            let news = found.into_iter().filter(|(is, path)| known.answers.insert(path.clone(), *is).unwrap_or(true) != *is);
            if news.count() > 0 {
                self.touch(Topic::Recent);
            }
        }
        self.places.there.lock().looking = false;
    }

    /// ¿El disco de esa carpeta guarda la marca de origen? FAT32 y exFAT no: Windows no avisaría al abrir un programa.
    pub(crate) fn folder_keeps_origin(self: &Arc<Self>, folder: &Path) -> bool {
        let mut known = self.places.origin.lock();
        if let Some((_, keeps)) = known.as_ref().filter(|(asked, _)| asked == folder) {
            return keeps.unwrap_or(true);
        }
        *known = Some((folder.to_owned(), None));
        let (session, folder) = (self.clone(), folder.to_owned());
        self.agent.shared.runtime.spawn_blocking(move || {
            let keeps = origin::is_supported(&folder);
            if let Some((_, answer)) = session.places.origin.lock().as_mut().filter(|(asked, _)| *asked == folder) {
                *answer = Some(keeps);
            }
            if !keeps {
                session.touch(Topic::Me);
            }
        });
        true
    }
}
