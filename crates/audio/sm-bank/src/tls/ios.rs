//! The system's TLS, through the Security framework, with the system's root certificates.

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// The TLS settings for the download agent.
pub(crate) fn config() -> TlsConfig {
    TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build()
}
