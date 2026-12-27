//! Quién puede administrar. En el navegador, con contraseña; desde la app, los equipos a los que se les dio permiso.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use altoque_core::discovery::network;
use altoque_core::security::{base32, random_bytes, same_bytes, sha256};
use altoque_core::{log, secure_file};
use axum::extract::FromRequestParts;
use chrono::Utc;
use http::request::Parts;
use http::{HeaderMap, Method, StatusCode, header};
use parking_lot::Mutex;
use pbkdf2::pbkdf2_hmac_array;
use sha2::Sha256;
use tokio::sync::Semaphore;

use super::Caller;
use crate::Hub;
use crate::config::{Password, Saved};
use crate::failure::{Failure, Result};

const COOKIE: &str = "altoque";
const DAY: i64 = 24 * 3600;
/// Se renueva mientras se use el panel.
const SESSION: i64 = 7 * DAY;
const ROUNDS: u32 = 600_000;
pub const MIN_PASSWORD: usize = 8;
const FREE_ATTEMPTS: u32 = 5;
const MAX_WAIT: u64 = 15 * 60;
/// Con tantos fallos seguidos, vengan de donde vengan, cada uno más se hace esperar: a quien cambia de dirección para seguir
/// probando no lo frena la cuenta de cada una.
const SUSPICIOUS: u32 = 20;
const SLOW: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Attempts {
    by_address: HashMap<IpAddr, Failures>,
    /// Los de todas las direcciones desde la última vez que alguien acertó.
    failures: u32,
}

#[derive(Default)]
struct Failures {
    count: u32,
    until: Option<Instant>,
}

pub struct Auth {
    /// Por el SHA-256 de su ficha, con el segundo en que vence. Se guardan porque el servidor se reinicia solo al
    /// actualizarse, y quien lo administra no tiene por qué notarlo.
    sessions: Saved<HashMap<String, i64>>,
    attempts: Mutex<Attempts>,
    /// Comprobar una contraseña cuesta procesador a propósito: de a dos. Quien está en el propio servidor va por su lado, y no
    /// espera detrás de nadie de la red.
    turns: Semaphore,
    own_turn: Semaphore,
    /// Hace falta para configurar el servidor por primera vez desde otro equipo. Sale en la consola y en el registro.
    pub setup_code: String,
}

fn fingerprint(token: &str) -> String {
    hex::encode(sha256(token.as_bytes()))
}

fn derive(password: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
    pbkdf2_hmac_array::<Sha256, 32>(password.as_bytes(), salt, rounds)
}

pub fn hash_password(password: &str) -> Password {
    let salt = random_bytes::<16>();
    Password { hash: hex::encode(derive(password, &salt, ROUNDS)), salt: hex::encode(salt), rounds: ROUNDS }
}

impl Auth {
    pub fn new(sessions: PathBuf) -> io::Result<Self> {
        let text = base32::encode(&random_bytes::<5>()).to_uppercase();
        // Si el archivo se dañó, basta con volver a entrar.
        let sessions = Saved::load(sessions.clone()).or_else(|_| {
            secure_file::remove(&sessions)?;
            Saved::load(sessions)
        })?;
        Ok(Self {
            sessions,
            attempts: Mutex::default(),
            turns: Semaphore::new(2),
            own_turn: Semaphore::new(1),
            setup_code: format!("{}-{}", &text[..4], &text[4..]),
        })
    }

    /// ¿Cuántos segundos tiene que esperar esa dirección para volver a probar?
    fn check_wait(&self, ip: IpAddr) -> Result<()> {
        let attempts = self.attempts.lock();
        let until = attempts.by_address.get(&ip).and_then(|a| a.until);
        let left = until.map(|until| until.saturating_duration_since(Instant::now()));
        match left.filter(|l| !l.is_zero()) {
            Some(left) => Err(Failure {
                status: StatusCode::TOO_MANY_REQUESTS,
                code: "wait",
                detail: Some((left.as_secs() + 1).to_string()),
            }),
            None => Ok(()),
        }
    }

    /// Devuelve si esto ya parece alguien probando contraseñas.
    fn record(&self, ip: IpAddr, ok: bool) -> bool {
        let mut attempts = self.attempts.lock();
        if ok {
            attempts.by_address.remove(&ip);
            attempts.failures = 0;
            return false;
        }
        if attempts.by_address.len() > 5000 {
            attempts.by_address.clear();
        }
        attempts.failures = attempts.failures.saturating_add(1);
        let entry = attempts.by_address.entry(ip).or_default();
        entry.count += 1;
        if entry.count >= FREE_ATTEMPTS {
            let wait = 30u64 << (entry.count - FREE_ATTEMPTS).min(10);
            entry.until = Some(Instant::now() + Duration::from_secs(wait.min(MAX_WAIT)));
        }
        attempts.failures >= SUSPICIOUS
    }

    pub async fn check_password(&self, ip: IpAddr, stored: Password, given: String) -> Result<()> {
        self.check_wait(ip)?;
        let is_here = network::is_this_computer(ip);
        let turns = if is_here { &self.own_turn } else { &self.turns };
        let _turn = turns.acquire().await.map_err(std::io::Error::other)?;
        // Mientras esperaba su turno pudo gastar sus intentos con otras peticiones a la vez.
        self.check_wait(ip)?;
        let matches = tokio::task::spawn_blocking(move || {
            let (salt, hash) = (hex::decode(&stored.salt).unwrap_or_default(), hex::decode(&stored.hash).unwrap_or_default());
            same_bytes(&derive(&given, &salt, stored.rounds.max(1)), &hash)
        });
        let ok = matches.await.map_err(std::io::Error::other)?;
        if self.record(ip, ok) && !is_here {
            // Sin soltar el turno: los demás intentos esperan detrás.
            tokio::time::sleep(SLOW).await;
        }
        if ok { Ok(()) } else { Err(Failure::new(StatusCode::UNAUTHORIZED, "password")) }
    }

    pub fn check_setup_code(&self, ip: IpAddr, given: &str) -> Result<()> {
        self.check_wait(ip)?;
        let clean: String = given.to_uppercase().chars().filter(char::is_ascii_alphanumeric).collect();
        let ok = same_bytes(clean.as_bytes(), self.setup_code.replace('-', "").as_bytes());
        self.record(ip, ok);
        if ok { Ok(()) } else { Err(Failure::new(StatusCode::UNAUTHORIZED, "code")) }
    }

    /// Abre una sesión. Devuelve la cabecera con su cookie.
    pub fn open(&self, secure: bool) -> String {
        let token = hex::encode(random_bytes::<32>());
        let now = Utc::now().timestamp();
        self.sessions.touch(|all| {
            all.retain(|_, until| *until > now);
            all.insert(fingerprint(&token), now + SESSION);
        });
        self.keep_sessions();
        cookie(&token, SESSION, secure)
    }

    pub fn close(&self, headers: &HeaderMap, secure: bool) -> String {
        let closed = token(headers).and_then(|token| self.sessions.touch(|all| all.remove(&fingerprint(token))));
        if closed.is_some() {
            self.keep_sessions();
        }
        cookie("", 0, secure)
    }

    /// Cierra todas (cambió la contraseña).
    pub fn close_all(&self) {
        if !self.sessions.touch(std::mem::take).is_empty() {
            self.keep_sessions();
        }
    }

    fn keep_sessions(&self) {
        if let Err(error) = self.sessions.save() {
            log::write(format!("No se pudieron guardar las sesiones del panel: {error}"));
        }
    }

    fn is_open(&self, headers: &HeaderMap) -> bool {
        let Some(token) = token(headers) else { return false };
        let (key, now) = (fingerprint(token), Utc::now().timestamp());
        let renewed = self.sessions.touch(|all| {
            let until = all.get_mut(&key).filter(|until| **until > now)?;
            // Una vez al día alcanza, y así no se escribe en el disco con cada clic.
            let due = now + SESSION - *until > DAY;
            if due {
                *until = now + SESSION;
            }
            Some(due)
        });
        if renewed == Some(true) {
            self.keep_sessions();
        }
        renewed.is_some()
    }
}

fn cookie(token: &str, seconds: i64, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{COOKIE}={token}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Strict{secure}")
}

fn token(headers: &HeaderMap) -> Option<&str> {
    let all = headers.get_all(header::COOKIE).into_iter().filter_map(|v| v.to_str().ok());
    all.flat_map(|v| v.split(';')).filter_map(|c| c.trim().split_once('=')).find(|(name, _)| *name == COOKIE).map(|(_, v)| v)
}

/// Quien pregunta y qué puede ver.
#[derive(Debug, Clone)]
pub struct Visitor {
    pub caller: Caller,
    pub member: bool,
    pub admin: bool,
}

impl Visitor {
    pub fn of(hub: &Hub, parts: &Parts) -> Result<Self> {
        let caller = parts.extensions.get::<Caller>().cloned().ok_or_else(Failure::forbidden)?;
        let (member, admin) = match &caller {
            Caller::Device { id, .. } => (hub.devices.is_member(id), hub.devices.is_admin(id)),
            // La contraseña no viaja sin cifrar: desde otro equipo, el panel solo funciona por HTTPS.
            Caller::Browser { ip, secure } => {
                (false, (*secure || network::is_this_computer(*ip)) && hub.auth.is_open(&parts.headers))
            }
        };
        Ok(Self { caller, member, admin })
    }
}

impl FromRequestParts<Arc<Hub>> for Visitor {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, hub: &Arc<Hub>) -> Result<Self> {
        let visitor = Self::of(hub, parts)?;
        let browser = matches!(visitor.caller, Caller::Browser { .. });
        if browser && !visitor.admin && !hub.config.read(|c| c.browser_access) {
            return Err(Failure::new(StatusCode::FORBIDDEN, "browserOff"));
        }
        Ok(visitor)
    }
}

/// Solo deja pasar a quien administra.
pub struct Admin;

impl FromRequestParts<Arc<Hub>> for Admin {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, hub: &Arc<Hub>) -> Result<Self> {
        if Visitor::of(hub, parts)?.admin { Ok(Self) } else { Err(Failure::new(StatusCode::UNAUTHORIZED, "login")) }
    }
}

/// Un equipo con Al Toque, identificado por la clave de su certificado.
pub struct Device(pub String);

impl FromRequestParts<Arc<Hub>> for Device {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, _: &Arc<Hub>) -> Result<Self> {
        match parts.extensions.get::<Caller>() {
            Some(Caller::Device { id, .. }) => Ok(Self(id.clone())),
            _ => Err(Failure::forbidden()),
        }
    }
}

/// Una página cualquiera de internet no puede usar el navegador de quien administra para llegar al servidor: ni con un
/// nombre propio que apunte a esta IP (se revisa `Host`), ni mandando órdenes desde su página (se revisan `Origin` y una
/// cabecera que otra página no puede poner).
pub fn check_browser(hub: &Hub, method: &Method, headers: &HeaderMap, path: &str) -> Result<()> {
    let text = |name| headers.get(name).and_then(|v: &http::HeaderValue| v.to_str().ok());
    let host = text(header::HOST).unwrap_or_default();
    if !hub.is_own_host(host) {
        return Err(Failure::new(StatusCode::MISDIRECTED_REQUEST, "host"));
    }
    if matches!(*method, Method::GET | Method::HEAD) {
        return Ok(());
    }
    let origin = text(header::ORIGIN).map(|o| o.split_once("://").map_or(o, |(_, host)| host));
    let marked = headers.contains_key("x-altoque") || !path.starts_with("/api/admin");
    if origin.is_some_and(|o| o != host) || !marked { Err(Failure::forbidden()) } else { Ok(()) }
}
