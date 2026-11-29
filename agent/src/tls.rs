//! The listener's certificate: self-signed, made at the first start and kept.

use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tracing::{info, warn};

/// SHA-256.
pub type Digest = [u8; 32];

fn sha256(data: &[u8]) -> Digest {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().try_into().expect("32 bytes")
}

/// TLS of the listener: a self-signed certificate, kept across
/// starts (`load_or_make_tls_server`) or made fresh (`make_tls_server`).
pub struct TlsServer {
    pub acceptor: tokio_rustls::TlsAcceptor,
    pub cert_hash: Digest,
}

pub fn make_tls_server() -> anyhow::Result<TlsServer> {
    let made = rcgen::generate_simple_self_signed(vec!["lunaris-mini".to_string()])?;
    let cert: CertificateDer<'static> = made.cert.der().clone();
    let cert_hash = sha256(&cert);
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)?;
    Ok(TlsServer { acceptor: tokio_rustls::TlsAcceptor::from(Arc::new(config)), cert_hash })
}

/// Files of the listener's kept certificate, next to the agent's config.
pub const TLS_CERT_FILE: &str = "direct_tls_cert.der";
pub const TLS_KEY_FILE: &str = "direct_tls_key.der";

fn tls_server_from(cert: Vec<u8>, key: Vec<u8>) -> anyhow::Result<TlsServer> {
    let cert = CertificateDer::from(cert);
    let cert_hash = sha256(&cert);
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)?;
    Ok(TlsServer { acceptor: tokio_rustls::TlsAcceptor::from(Arc::new(config)), cert_hash })
}

/// The listener's certificate kept in `dir` (made and saved there the first
/// time): servers that added this computer by address pin it, so it must
/// not change when the agent or its listener starts again. A pair that
/// can't be read or used is replaced (those servers then need a key reset);
/// one that can't be saved is used for this start only.
pub fn load_or_make_tls_server(dir: &std::path::Path) -> anyhow::Result<TlsServer> {
    let (cert_path, key_path) = (dir.join(TLS_CERT_FILE), dir.join(TLS_KEY_FILE));
    match (std::fs::read(&cert_path), std::fs::read(&key_path)) {
        (Ok(cert), Ok(key)) => match tls_server_from(cert, key) {
            Ok(tls) => return Ok(tls),
            Err(e) => warn!("The kept certificate in {} can't be used ({}): making a new one", dir.display(), e),
        },
        (Err(e), _) | (_, Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
            warn!("The kept certificate in {} can't be read ({}): making a new one", dir.display(), e)
        }
        _ => {}
    }
    let made = rcgen::generate_simple_self_signed(vec!["lunaris-mini".to_string()])?;
    let (cert, key) = (made.cert.der().to_vec(), made.signing_key.serialize_der());
    // The key first: a certificate is never kept without its key.
    let saved = crate::pairing::write_private(&key_path, &key).and_then(|()| crate::pairing::write_private(&cert_path, &cert));
    match saved {
        Ok(()) => info!("Made the listener's certificate, kept in {}", dir.display()),
        Err(e) => warn!(
            "The listener's certificate could not be kept in {} ({}): a new one comes at each start, and servers that \
             added this computer by address will need a key reset after it",
            dir.display(),
            e
        ),
    }
    tls_server_from(cert, key)
}

/// The tests' clients: the certificate is not what they check.
#[cfg(test)]
pub(crate) mod test_client {
    use super::*;
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::CryptoProvider;
    use rustls::pki_types::{ServerName, UnixTime};
    use rustls::{DigitallySignedStruct, SignatureScheme};

    /// Accepts the agent's self-signed certificate: there is nothing to check it
    /// against. The password proof is bound to this certificate's hash, which is
    /// what stops a man in the middle. Handshake signatures are still verified,
    /// so the peer must own the key of the certificate it shows.
    #[derive(Debug)]
    struct AcceptAnyCert(Arc<CryptoProvider>);

    impl ServerCertVerifier for AcceptAnyCert {
        fn verify_server_cert(
            &self,
            _end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp_response: &[u8],
            _now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            Ok(ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    pub(crate) fn client_tls_config() -> Result<Arc<rustls::ClientConfig>, rustls::Error> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyCert(provider)))
            .with_no_client_auth();
        Ok(Arc::new(config))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cert_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lunaris-tls-{}-{}", name, crate::pairing::to_hex(&crate::pairing::random_bytes(6))));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_kept_certificate_is_the_same_at_every_start() {
        let dir = cert_dir("kept");
        let first = load_or_make_tls_server(&dir).unwrap().cert_hash;
        let again = load_or_make_tls_server(&dir).unwrap().cert_hash;
        assert_eq!(first, again);
        // Fresh ones (tests, the gateway's agent) differ.
        assert_ne!(make_tls_server().unwrap().cert_hash, first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(TLS_KEY_FILE)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_kept_certificate_is_replaced_and_kept_again() {
        let dir = cert_dir("broken");
        let first = load_or_make_tls_server(&dir).unwrap().cert_hash;
        std::fs::write(dir.join(TLS_KEY_FILE), b"not a key").unwrap();
        let replaced = load_or_make_tls_server(&dir).unwrap().cert_hash;
        assert_ne!(replaced, first);
        assert_eq!(load_or_make_tls_server(&dir).unwrap().cert_hash, replaced);
        // A certificate without its key: made again.
        std::fs::remove_file(dir.join(TLS_KEY_FILE)).unwrap();
        let remade = load_or_make_tls_server(&dir).unwrap().cert_hash;
        assert_ne!(remade, replaced);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
