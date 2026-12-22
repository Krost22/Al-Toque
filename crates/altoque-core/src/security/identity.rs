//! Identidad criptográfica de este equipo: un par de claves ECDSA P-256 y un certificado autofirmado sin datos
//! personales. El deviceId se deriva de la clave pública.

use std::io;
use std::sync::Arc;

use chrono::{Duration, Utc};
use p256::SecretKey;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::pkcs8::EncodePrivateKey;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::CertifiedKey;
use zeroize::Zeroizing;

use super::{SecretProtector, keys, pkcs12, sha256};
use crate::{paths::AppPaths, secure_file};

/// Marca del formato propio: después va el escalar de la clave. Las versiones 0.2.x guardaban un PKCS#12.
const MAGIC: &[u8] = b"ATQR1";

#[derive(Clone)]
pub struct DeviceIdentity {
    secret: SecretKey,
    certified: Arc<CertifiedKey>,
    /// SubjectPublicKeyInfo en DER.
    pub public_key: Vec<u8>,
    /// SHA-256 de la clave pública.
    pub fingerprint: [u8; 32],
    pub device_id: String,
}

impl DeviceIdentity {
    /// Dice también si se creó ahora (no había, o la guardada es de otro usuario o equipo).
    pub fn load_or_create(paths: &AppPaths, protector: &dyn SecretProtector) -> io::Result<(Self, bool)> {
        if let Some(identity) = secure_file::read(&paths.identity_file())
            .and_then(|stored| protector.unprotect(&stored))
            .map(Zeroizing::new)
            .and_then(|plain| Self::decode(&plain))
        {
            return Ok((identity, false));
        }
        let fresh = Self::generate();
        fresh.save(paths, protector)?;
        Ok((fresh, true))
    }

    fn decode(plain: &[u8]) -> Option<Self> {
        let scalar = Zeroizing::new(match plain.strip_prefix(MAGIC) {
            Some(own) => own.try_into().ok()?,
            None => pkcs12::p256_scalar(plain)?,
        });
        SecretKey::from_slice(&scalar[..]).ok().map(Self::from_secret)
    }

    pub fn generate() -> Self {
        loop {
            // Un escalar al azar es válido casi siempre; si no, se saca otro.
            if let Ok(secret) = SecretKey::from_slice(&Zeroizing::new(super::random_bytes::<32>())[..]) {
                return Self::from_secret(secret);
            }
        }
    }

    pub fn save(&self, paths: &AppPaths, protector: &dyn SecretProtector) -> io::Result<()> {
        let plain = Zeroizing::new([MAGIC, &self.secret.to_bytes()[..]].concat());
        secure_file::write(&paths.identity_file(), &protector.protect(&plain)?)
    }

    fn from_secret(secret: SecretKey) -> Self {
        let public_key = keys::spki_from_point(secret.public_key().to_sec1_point(false).as_bytes());
        let pkcs8 = secret.to_pkcs8_der().expect("una clave P-256 siempre se puede exportar");
        let der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.as_bytes().to_vec()));
        let certificate = self_signed(&der);
        let signer = rustls::crypto::ring::sign::any_supported_type(&der).expect("ring firma con P-256");
        Self {
            fingerprint: sha256(&public_key),
            device_id: keys::device_id(&public_key),
            public_key,
            certified: Arc::new(CertifiedKey::new(vec![certificate], signer)),
            secret,
        }
    }

    /// Certificado con clave privada, para TLS mutuo.
    pub fn certified(&self) -> Arc<CertifiedKey> {
        self.certified.clone()
    }

    /// Certificado y clave en DER, para servir HTTPS con la misma identidad.
    pub fn der(&self) -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
        let pkcs8 = self.secret.to_pkcs8_der().expect("una clave P-256 siempre se puede exportar");
        (self.certified.cert[0].clone(), PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.as_bytes().to_vec())))
    }
}

fn self_signed(key: &PrivateKeyDer<'static>) -> CertificateDer<'static> {
    use rcgen::{CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose};
    let pair = KeyPair::try_from(key).expect("clave P-256 recién exportada");
    let mut params = CertificateParams::default();
    // Un nombre al azar: el certificado no dice nada del equipo ni de su dueño.
    params.distinguished_name.push(DnType::CommonName, hex::encode_upper(super::random_bytes::<12>()));
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth, ExtendedKeyUsagePurpose::ClientAuth];
    let day = |offset: i64| {
        use chrono::Datelike;
        let date = (Utc::now() + Duration::days(offset)).date_naive();
        rcgen::date_time_ymd(date.year(), date.month() as u8, date.day() as u8)
    };
    params.not_before = day(-2);
    params.not_after = day(365 * 30);
    params.self_signed(&pair).expect("certificado autofirmado").der().clone()
}
