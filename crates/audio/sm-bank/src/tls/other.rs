//! rustls with the `ring` provider and the bundled Mozilla root certificates.

use ureq::tls::TlsConfig;

/// The TLS settings for the download agent. Installs `ring` as rustls's provider first.
pub(crate) fn config() -> TlsConfig {
    // `ring` is deprecated in rustls 0.23.48 in favor of `aws-lc-rs`, but `aws-lc-sys` breaks on
    // Windows MSVC (NASM include paths) and Android NDK builds, so we stay on `ring`.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    TlsConfig::default()
}
