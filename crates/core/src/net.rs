//! Plain HTTPS through Windows' own TLS. Fastrap never sends a login or cookie.

use crate::Result;
use serde::de::DeserializeOwned;
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .user_agent(concat!("Fastrap/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(8)))
            .build()
            .new_agent()
    })
}

pub fn bytes(url: &str, limit: Duration) -> Result<Vec<u8>> {
    let mut res = agent().get(url).config().timeout_global(Some(limit)).build().call()?;
    Ok(res.body_mut().with_config().limit(32 * 1024 * 1024).read_to_vec()?)
}

pub fn text(url: &str, limit: Duration) -> Result<String> {
    Ok(String::from_utf8_lossy(&bytes(url, limit)?).into_owned())
}

pub fn json<T: DeserializeOwned>(url: &str, limit: Duration) -> Result<T> {
    Ok(serde_json::from_slice(&bytes(url, limit)?)?)
}

/// A body to read as it arrives, for large downloads. Times out only when nothing arrives.
pub fn stream(url: &str) -> Result<Box<dyn Read + Send>> {
    let res = agent().get(url).config().timeout_recv_response(Some(Duration::from_secs(15))).timeout_per_read(Some(Duration::from_secs(20))).build().call()?;
    Ok(Box::new(res.into_body().into_reader()))
}
