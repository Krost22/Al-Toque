//! TLS mutuo con claves fijadas: no hay autoridades ni nombres, solo la clave pública de cada equipo.

use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{ResolvesClientCert, Resumption};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::{ClientHello, NoServerSessionStorage, ParsedCertificate, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, DigitallySignedStruct, DistinguishedName, ServerConfig, SignatureScheme, version};

use crate::info;
use crate::security::{DeviceIdentity, keys};

/// Protocolo de los servidores de Al Toque: HTTP sobre el mismo TLS mutuo.
pub const HUB_ALPN: &[u8] = b"altoque-hub/1";

pub type AcceptKey = Arc<dyn Fn(&[u8]) -> bool + Send + Sync>;

/// Solo cifrados AEAD con intercambio efímero; AES-128 primero, que es el más rápido con soporte del procesador.
static PROVIDER: LazyLock<Arc<CryptoProvider>> = LazyLock::new(|| {
    // `aws-lc-rs` traería claves poscuánticas, pero necesita un compilador de C para cada sistema.
    #[expect(deprecated, reason = "ring compila en todos los sistemas sin herramientas aparte")]
    let mut provider = rustls::crypto::ring::default_provider();
    provider.cipher_suites.sort_by_key(|suite| !format!("{:?}", suite.suite()).contains("AES_128_GCM"));
    provider.cipher_suites.sort_by_key(|suite| suite.tls13().is_none());
    Arc::new(provider)
});

/// El cifrado que usa toda la aplicación.
pub fn provider() -> Arc<CryptoProvider> {
    PROVIDER.clone()
}

/// Comprueba la clave del otro lado y la recuerda: es su identidad.
struct PinnedKeys {
    accept: AcceptKey,
    seen: Mutex<Option<Vec<u8>>>,
}

impl std::fmt::Debug for PinnedKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PinnedKeys")
    }
}

impl PinnedKeys {
    fn check(&self, certificate: &CertificateDer<'_>) -> Result<(), rustls::Error> {
        let spki = ParsedCertificate::try_from(certificate)?.subject_public_key_info().to_vec();
        let accepted = keys::is_acceptable(&spki) && (self.accept)(&spki);
        *self.seen.lock() = Some(spki);
        accepted.then_some(()).ok_or(rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure))
    }
}

macro_rules! signature_checks {
    () => {
        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls12_signature(message, cert, dss, &PROVIDER.signature_verification_algorithms)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls13_signature(message, cert, dss, &PROVIDER.signature_verification_algorithms)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            PROVIDER.signature_verification_algorithms.supported_schemes()
        }
    };
}

impl ServerCertVerifier for PinnedKeys {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.check(end_entity).map(|()| ServerCertVerified::assertion())
    }

    signature_checks!();
}

impl ClientCertVerifier for PinnedKeys {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        self.check(end_entity).map(|()| ClientCertVerified::assertion())
    }

    signature_checks!();
}

#[derive(Debug)]
struct OwnKey(Arc<CertifiedKey>);

impl ResolvesClientCert for OwnKey {
    fn resolve(&self, _hints: &[&[u8]], _schemes: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }

    fn has_certs(&self) -> bool {
        true
    }
}

impl ResolvesServerCert for OwnKey {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
}

/// La clave que presentó el otro lado, si llegó a presentarla.
pub struct SeenKey(Arc<PinnedKeys>);

impl SeenKey {
    pub fn take(&self) -> Option<Vec<u8>> {
        self.0.seen.lock().take()
    }
}

/// Sin reanudación de sesiones TLS: cada conexión vuelve a comprobar la clave.
pub fn client(identity: &DeviceIdentity, alpn: &[u8], accept: AcceptKey) -> (Arc<ClientConfig>, SeenKey) {
    let verifier = Arc::new(PinnedKeys { accept, seen: Mutex::new(None) });
    let mut config = ClientConfig::builder_with_provider(PROVIDER.clone())
        .with_protocol_versions(&[&version::TLS13, &version::TLS12])
        .expect("ring admite TLS 1.2 y 1.3")
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_client_cert_resolver(Arc::new(OwnKey(identity.certified())));
    config.alpn_protocols = vec![alpn.to_vec()];
    config.resumption = Resumption::disabled();
    (Arc::new(config), SeenKey(verifier))
}

pub fn server(identity: &DeviceIdentity, alpn: &[&[u8]], accept: AcceptKey) -> (Arc<ServerConfig>, SeenKey) {
    let verifier = Arc::new(PinnedKeys { accept, seen: Mutex::new(None) });
    let mut config = ServerConfig::builder_with_provider(PROVIDER.clone())
        .with_protocol_versions(&[&version::TLS13, &version::TLS12])
        .expect("ring admite TLS 1.2 y 1.3")
        .with_client_cert_verifier(verifier.clone())
        .with_cert_resolver(Arc::new(OwnKey(identity.certified())));
    config.alpn_protocols = alpn.iter().map(|a| a.to_vec()).collect();
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    (Arc::new(config), SeenKey(verifier))
}

/// HTTPS para navegadores (el panel de administración), con el certificado de este equipo.
pub fn browser(identity: &DeviceIdentity) -> Arc<ServerConfig> {
    let mut config = ServerConfig::builder_with_provider(PROVIDER.clone())
        .with_protocol_versions(&[&version::TLS13, &version::TLS12])
        .expect("ring admite TLS 1.2 y 1.3")
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(OwnKey(identity.certified())));
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(config)
}

pub fn server_name() -> ServerName<'static> {
    ServerName::try_from("altoque.local").expect("nombre válido")
}

pub const PEER_ALPN: &[u8] = info::ALPN;
