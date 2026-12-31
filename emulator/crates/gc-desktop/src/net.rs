//! HTTPS requests to GitHub, for the update check and the homebrew
//! downloads: ureq with rustls and Mozilla's root certificates built in.

use std::sync::Arc;
use std::time::Duration;

use crate::about::{APP_NAME, VERSION};

/// The GitHub repository releases are published in.
pub(crate) const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// How long connecting may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// An HTTPS-only client whose requests take at most `timeout`, all told.
/// With `max_redirects` 0 a redirect is returned rather than followed. An
/// error status is a response, not an error.
pub(crate) fn agent(timeout: Duration, max_redirects: u32) -> ureq::Agent {
    use ureq::tls::{TlsConfig, TlsProvider};
    #[expect(
        deprecated,
        reason = "ring lacks post-quantum key exchange, which reading public files \
                  does not need; aws-lc-rs would need CMake and NASM on Windows"
    )]
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(crypto)
                .build(),
        )
        .https_only(true)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(timeout))
        .max_redirects(max_redirects)
        .http_status_as_error(false)
        .user_agent(format!("{APP_NAME}/{VERSION}"))
        .build()
        .new_agent()
}

/// The file at `url`, refusing one over `limit` bytes.
pub(crate) fn download(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut response = agent.get(url).call().map_err(|error| error.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("GitHub answered {status}"));
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|error| error.to_string())
}
