//! Hosts whose certificates chain to a root that no operating system carries.
//!
//! The Moscow Exchange's ISS service (`iss.moex.com`) is certified by the Russian Trusted Root CA
//! (the Ministry of Digital Development's), which is not among the roots a request trusts, so it
//! fails with "self-signed certificate in certificate chain". That one root is trusted for that one
//! host and for nothing else: the agent that asks it trusts no other root, and no other host is
//! asked with that agent, so a certificate that CA issued for any other name is as refused here as
//! anywhere.
//! The root is `assets/certs/russian_trusted_root_ca.der`, valid until 2032-02-27; where it comes
//! from and how to renew it is in [`docs/network-proxy.md`](../../../docs/network-proxy.md).

use super::current;
use ureq::config::ConfigBuilder;
use ureq::tls::{Certificate, RootCerts, TlsConfig};
use ureq::typestate::AgentScope;

/// The Russian Trusted Root CA, DER.
const RUSSIAN_TRUSTED_ROOT_CA: &[u8] =
    include_bytes!("../../../assets/certs/russian_trusted_root_ca.der");

/// The only host that is asked with that root.
const MOEX_ISS: &str = "iss.moex.com";

/// Whether `url` is asked with the Russian root: the host is the Moscow Exchange's, exactly.
pub(super) fn is_russian_rooted(url: &str) -> bool {
    current::host_of(url).is_some_and(|host| host.eq_ignore_ascii_case(MOEX_ISS))
}

/// `config` trusting the Russian root and no other.
pub(super) fn trusting_only_the_russian_root(
    config: ConfigBuilder<AgentScope>,
) -> ConfigBuilder<AgentScope> {
    config.tls_config(
        TlsConfig::builder()
            .root_certs(RootCerts::new_with_certs(&[Certificate::from_der(
                RUSSIAN_TRUSTED_ROOT_CA,
            )]))
            .build(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    /// What the Ministry publishes for the root (gu-st.ru, russian_trusted_root_ca_pem.crt), and
    /// what iss.moex.com sends as the root of its chain, checked 2026-12-15.
    const FINGERPRINT: &str = "d26d2d0231b7c39f92cc738512ba54103519e4405d68b5bd703e9788ca8ecf31";

    #[test]
    fn the_bundled_root_is_the_one_the_ministry_publishes() {
        let digest: String = Sha256::digest(RUSSIAN_TRUSTED_ROOT_CA)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(digest, FINGERPRINT);
    }

    #[test]
    fn only_the_moscow_exchanges_host_is_asked_with_it() {
        for url in [
            "https://iss.moex.com/iss/engines.json",
            "https://ISS.MOEX.COM/iss/engines.json",
        ] {
            assert!(is_russian_rooted(url), "{url}");
        }
        for url in [
            "https://moex.com/",
            "https://iss.moex.com.example.org/iss",
            "https://example.org/iss.moex.com",
            "https://eviliss.moex.com/",
            "http://iss.moex.com@example.org/",
            "not a url",
        ] {
            assert!(!is_russian_rooted(url), "{url}");
        }
    }
}
