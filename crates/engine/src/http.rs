//! The HTTP clients the transfers share (API design, surface F).
//!
//! rustls with the operating system's certificate verifier (teardown W7), HTTP/1.1 only (B3),
//! a keep-alive pool, the system proxy. Redirects and the `Referer` header are the engine's
//! own work, so the client does neither.

use std::time::Duration;

use url::{Host, Url};

use crate::error::EngineError;

pub fn default_user_agent() -> String {
    format!("Sluice/{}", env!("CARGO_PKG_VERSION"))
}

/// The client for transfers. `proxy` false leaves out every proxy (the system's and the
/// environment's), for addresses on this machine.
pub fn transfer_client(
    connect_timeout: Duration,
    proxy: bool,
) -> Result<reqwest::Client, EngineError> {
    let mut builder = reqwest::Client::builder()
        .http1_only()
        .connect_timeout(connect_timeout)
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(32)
        .redirect(reqwest::redirect::Policy::none())
        .referer(false);
    if !proxy {
        builder = builder.no_proxy();
    }
    Ok(builder.build()?)
}

/// True for addresses on this machine. Like browsers, Sluice never sends those through a
/// proxy.
pub fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clients_build_with_the_tls_stack() {
        assert!(default_user_agent().starts_with("Sluice/"));
        transfer_client(Duration::from_secs(15), true).expect("the proxied client should build");
        transfer_client(Duration::from_secs(15), false).expect("the direct client should build");
    }

    #[test]
    fn loopback_addresses_are_recognised() {
        let loopback = [
            "http://127.0.0.1:8080/a",
            "http://127.9.9.9/a",
            "http://[::1]/a",
            "http://localhost/a",
            "http://LocalHost./a",
            "http://app.localhost/a",
        ];
        for address in loopback {
            assert!(is_loopback(&Url::parse(address).unwrap()), "{address}");
        }
        let elsewhere = [
            "http://128.0.0.1/a",
            "http://example.org/a",
            "http://localhost.example.org/a",
            "http://[::2]/a",
        ];
        for address in elsewhere {
            assert!(!is_loopback(&Url::parse(address).unwrap()), "{address}");
        }
    }
}
