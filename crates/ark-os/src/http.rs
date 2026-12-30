//! HTTP clients that share one reading of the computer's certificates.

use std::sync::OnceLock;

/// Where every HTTP client of ARK starts. It trusts what a plain [`reqwest::Client::builder`]
/// does, the computer's certificates and Mozilla's, but the computer's are read once per run:
/// macOS takes about 100 ms to give them, and serves one caller at a time. A certificate
/// added while ARK runs counts after a restart.
pub fn builder() -> reqwest::ClientBuilder {
    static CERTIFICATES: OnceLock<Vec<reqwest::Certificate>> = OnceLock::new();
    let certificates = CERTIFICATES.get_or_init(|| {
        rustls_native_certs::load_native_certs()
            .certs
            .iter()
            .filter_map(|der| reqwest::Certificate::from_der(der).ok())
            .collect()
    });
    certificates.iter().cloned().fold(
        reqwest::Client::builder().tls_built_in_native_certs(false),
        reqwest::ClientBuilder::add_root_certificate,
    )
}

/// A client with no settings of its own.
pub fn client() -> reqwest::Client {
    builder().build().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    #[test]
    fn a_second_client_does_not_read_the_certificates_again() {
        super::builder().build().unwrap();
        let start = Instant::now();
        for _ in 0..20 {
            super::builder().build().unwrap();
        }
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "{:?}",
            start.elapsed()
        );
    }
}
