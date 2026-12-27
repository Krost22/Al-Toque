//! Los datos del servidor en disco: JSON legible, escrito de forma atómica y solo para la cuenta con la que corre.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use altoque_core::hub::Rules;
use altoque_core::secure_file::{self, Stored};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Un valor que se guarda en su archivo cada vez que cambia.
pub struct Saved<T> {
    path: PathBuf,
    value: Mutex<T>,
}

impl<T: Clone + Default + Serialize + DeserializeOwned> Saved<T> {
    /// Si ni el archivo ni su copia se entienden, falla: seguir como si no hubiera nada dejaría el servidor sin contraseña, a
    /// disposición del primero que entre.
    pub fn load(path: PathBuf) -> io::Result<Self> {
        let value = match secure_file::load(&path, |bytes| serde_json::from_slice(bytes).ok())? {
            Stored::Good(value) => value,
            Stored::Missing => T::default(),
            Stored::Damaged => return Err(damaged(&path)),
        };
        Ok(Self { path, value: Mutex::new(value) })
    }

    pub fn read<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.value.lock())
    }

    /// Cambia el valor y lo guarda. Si no se puede guardar, queda como estaba.
    pub fn update<R>(&self, change: impl FnOnce(&mut T) -> R) -> io::Result<R> {
        let mut value = self.value.lock();
        let mut next = value.clone();
        let result = change(&mut next);
        secure_file::save(&self.path, &serde_json::to_vec_pretty(&next).map_err(io::Error::other)?)?;
        *value = next;
        Ok(result)
    }

    /// Cambia algo que no urge guardar (cuándo se vio a cada equipo).
    pub fn touch<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
        change(&mut self.value.lock())
    }

    /// Guarda lo que se haya cambiado con `touch`.
    pub fn save(&self) -> io::Result<()> {
        self.update(|_| ())
    }
}

pub fn damaged(path: &Path) -> io::Error {
    let text =
        format!("«{}» está dañado, y su copia también. Recupéralo de una copia de la carpeta de datos.", secure_file::name(path));
    io::Error::new(io::ErrorKind::InvalidData, text)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub name: String,
    /// `None` hasta que alguien configura el servidor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<Password>,
    /// Los equipos que piden unirse entran sin esperar.
    pub auto_accept: bool,
    /// Los almacenes abiertos a toda la red se ven también desde un navegador, sin instalar nada.
    pub browser_access: bool,
    /// Guardar y repartir en la red las actualizaciones de Al Toque.
    pub share_updates: bool,
    /// Actualizar este servidor solo.
    pub auto_update: bool,
    /// Días que se guarda la actividad.
    pub keep_days: u32,
    pub rules: Rules,
    pub stores: Vec<StoreConfig>,
    /// Nombres con los que se puede abrir el panel, además de la IP y los nombres de la red local.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            name: String::new(),
            password: None,
            auto_accept: false,
            browser_access: true,
            share_updates: true,
            auto_update: true,
            keep_days: 90,
            rules: Rules::default(),
            stores: Vec::new(),
            hosts: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Password {
    pub salt: String,
    pub hash: String,
    pub rounds: u32,
}

/// Un almacén. Su contenido es una carpeta normal: también se puede cambiar con el explorador del propio servidor.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoreConfig {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Relativa a la carpeta de almacenes o, si se comparte una que ya existía, absoluta.
    pub folder: PathBuf,
    /// Solo la ven los equipos unidos.
    pub members_only: bool,
    /// Familias ("image") o extensiones (".pdf") que se admiten; vacío = todo.
    pub only: Vec<String>,
    /// Lo que va arriba.
    pub pinned: BTreeSet<String>,
    pub created: DateTime<Utc>,
}
