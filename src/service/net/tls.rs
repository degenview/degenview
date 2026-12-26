//! Which certificate authorities a connection trusts where the app does the TLS handshake itself:
//! the WebSockets and a PostgreSQL server. (`ureq` does its own for HTTP, with the bundled roots.)
//!
//! Two lists together. The system's own holds what the person or their company added, such as the
//! root of a proxy that inspects TLS. It is not complete on Windows, which ships few roots and
//! fetches the others when a program first verifies a certificate through the system's own API.
//! Reading the store does not make it do so. The list compiled into the app (Mozilla's, the one
//! `ureq` uses) is there for the roots that Windows has not fetched yet.

use std::sync::Arc;
use tokio_rustls::rustls::crypto::ring;
use tokio_rustls::rustls::pki_types::CertificateDer;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

/// The settings of a TLS connection made now. The system's list is read each time, so a root added
/// while the app runs counts from the next connection on.
pub(in crate::service) fn client_config() -> Arc<ClientConfig> {
    let system = rustls_native_certs::load_native_certs();
    if system.certs.is_empty() {
        eprintln!(
            "DegenView: no roots in the system's list: {:?}",
            system.errors
        );
    }
    let roots = trusted_roots(system.certs);
    let config = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("ring speaks the default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

/// The bundled roots and those of `system` that can be read.
fn trusted_roots(system: Vec<CertificateDer<'static>>) -> RootCertStore {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    roots.add_parsable_certificates(system);
    roots
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
    use std::time::Duration;
    use tokio_rustls::rustls::client::WebPkiServerVerifier;
    use tokio_rustls::rustls::client::danger::ServerCertVerifier;
    use tokio_rustls::rustls::pki_types::{ServerName, UnixTime};
    use tokio_rustls::rustls::{CertificateError, Error};

    /// What `api.derivws.com` sent on 2026-12-27: its certificate and the authority that signed it,
    /// which Google's "GTS Root R4" signed.
    const DERIV: &[u8] = include_bytes!("testdata/derivws_com.der");
    const DERIV_ISSUER: &[u8] = include_bytes!("testdata/google_we1.der");

    /// Whether `roots` vouch for `host`'s certificate on 2026-12-27, when all of these are valid.
    fn verify(
        roots: RootCertStore,
        host: &'static str,
        certificate: &CertificateDer<'_>,
        issuers: &[CertificateDer<'_>],
    ) -> Result<(), Error> {
        let provider = Arc::new(ring::default_provider());
        let now = UnixTime::since_unix_epoch(Duration::from_secs(1_798_329_600));
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .expect("a verifier")
            .verify_server_cert(
                certificate,
                issuers,
                &ServerName::try_from(host).expect("a host name"),
                &[],
                now,
            )
            .map(|_| ())
    }

    fn is_unknown_issuer(result: &Result<(), Error>) -> bool {
        matches!(
            result,
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer))
        )
    }

    /// An authority of a company's own, and a certificate it signed for `host`.
    fn private_authority(host: &str) -> (CertificateDer<'static>, CertificateDer<'static>) {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params
            .distinguished_name
            .push(DnType::CommonName, "A company's own root");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let root = params.self_signed(&key).unwrap().der().clone();
        let issuer = Issuer::new(params, key);
        let certificate = CertificateParams::new(vec![host.to_owned()])
            .unwrap()
            .signed_by(&KeyPair::generate().unwrap(), &issuer)
            .unwrap()
            .der()
            .clone();
        (root, certificate)
    }

    #[test]
    fn a_public_server_is_trusted_where_the_system_does_not_hold_its_root_yet() {
        let certificate = CertificateDer::from(DERIV);
        let issuers = [CertificateDer::from(DERIV_ISSUER)];
        let check = |roots| verify(roots, "api.derivws.com", &certificate, &issuers);
        // The system's list alone, without the root: what a new Windows has.
        let (other_root, _) = private_authority("db.example");
        let mut system_only = RootCertStore::empty();
        system_only.add(other_root.clone()).unwrap();
        assert!(is_unknown_issuer(&check(system_only)));

        assert_eq!(check(trusted_roots(vec![other_root])), Ok(()));
        // Nor does a system that gives no list at all stop a connection.
        assert_eq!(check(trusted_roots(Vec::new())), Ok(()));
    }

    #[test]
    fn a_root_the_system_was_given_is_trusted_and_an_unknown_one_is_not() {
        let (root, certificate) = private_authority("db.example");
        let check = |roots| verify(roots, "db.example", &certificate, &[]);
        assert_eq!(check(trusted_roots(vec![root])), Ok(()));
        assert!(is_unknown_issuer(&check(trusted_roots(Vec::new()))));
    }
}
