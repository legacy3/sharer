//! Detection of local SOCKS5 services on ports 9050 and 9150.

use std::{
    io::{Read as _, Write as _},
    net::SocketAddr,
    time::Duration,
};

#[cfg(windows)]
use hyper_util::client::proxy::matcher::Matcher;
use socket2::{Domain, Protocol, Socket, Type};

use crate::upload::UploadRoute;

const PROBE_TIMEOUT: Duration = Duration::from_millis(150);
const TOR_PORTS: [u16; 2] = [9050, 9150];

trait SocksProbe {
    fn is_socks5(&self, address: SocketAddr) -> bool;
}

#[derive(Clone, Copy, Debug)]
struct SystemSocksProbe;

impl SocksProbe for SystemSocksProbe {
    fn is_socks5(&self, address: SocketAddr) -> bool {
        let Ok(mut socket) = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)) else {
            return false;
        };

        if socket.set_read_timeout(Some(PROBE_TIMEOUT)).is_err()
            || socket.set_write_timeout(Some(PROBE_TIMEOUT)).is_err()
            || socket
                .connect_timeout(&address.into(), PROBE_TIMEOUT)
                .is_err()
            || socket.write_all(&[5, 1, 0]).is_err()
        {
            return false;
        }

        let mut response = [0_u8; 2];

        socket.read_exact(&mut response).is_ok() && response == [5, 0]
    }
}

/// A local endpoint that responds to a SOCKS5 greeting on port 9050 or 9150.
///
/// The greeting does not establish Tor routing or anonymity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TorProxy {
    url: String,
}

impl TorProxy {
    /// Detect a local SOCKS5 endpoint on port 9050 or 9150.
    #[must_use]
    pub fn detect() -> Option<Self> {
        detect_with(&SystemSocksProbe)
    }

    /// Return the `socks5h` URL, which keeps DNS resolution inside the proxy.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }
}

/// Prefer a detected local SOCKS5 proxy, optionally refusing a direct fallback.
///
/// Private addresses are no exception, because nobody would notice a way around the proxy.
/// What `localhost` is, and whether it can be reached, depends on the other end of it.
///
/// # Errors
///
/// Returns an error when a proxy is required but no supported local endpoint responds.
pub fn preferred_upload_route(require_proxy: bool) -> Result<UploadRoute, TorUnavailableError> {
    if let Some(proxy) = TorProxy::detect() {
        Ok(UploadRoute::Socks5(proxy.url().to_owned()))
    } else if require_proxy {
        Err(TorUnavailableError)
    } else {
        Ok(UploadRoute::Direct)
    }
}

/// Return the proxy that the settings of Windows have for HTTPS in particular.
///
/// It is an ordinary one, named like `https=proxy.example:8080`.
/// hyper-util 0.1.22 expects TLS from it, so every request through it would fail.
/// Every other proxy that it finds is reached as its setting says.
#[must_use]
pub fn windows_https_proxy(address: &str) -> Option<String> {
    #[cfg(windows)]
    {
        ordinary_https_proxy(&Matcher::from_env(), &Matcher::from_system(), address)
    }

    #[cfg(not(windows))]
    {
        let _ = address;

        None
    }
}

/// The address of a Windows proxy for HTTPS, spoken to without TLS.
///
/// A proxy from the environment, or one for all protocols, says itself how it is reached.
///
/// hyper-util prefers `HTTPS_PROXY` to the entry for HTTPS, and that entry to `ALL_PROXY`.
#[cfg(windows)]
fn ordinary_https_proxy(environment: &Matcher, system: &Matcher, address: &str) -> Option<String> {
    let without_tls = format!("http:{}", address.strip_prefix("https:")?);
    let proxy_in = |settings: &Matcher, address: &str| {
        Some(settings.intercept(&address.parse().ok()?)?.uri().clone())
    };
    let proxy = proxy_in(system, address);

    if proxy == proxy_in(environment, address) || proxy == proxy_in(system, &without_tls) {
        return None;
    }

    proxy?
        .to_string()
        .strip_prefix("https:")
        .map(|host| format!("http:{host}"))
}

/// No local SOCKS5 endpoint is available on port 9050 or 9150.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("A proxy is required, but no SOCKS5 service was found on 127.0.0.1:9050 or :9150")]
pub struct TorUnavailableError;

fn detect_with(probe: &impl SocksProbe) -> Option<TorProxy> {
    TOR_PORTS.iter().find_map(|port| {
        let address = SocketAddr::from(([127, 0, 0, 1], *port));

        probe.is_socks5(address).then(|| TorProxy {
            url: format!("socks5h://{address}"),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct FixedProbe {
        open_port: u16,
    }

    impl SocksProbe for FixedProbe {
        fn is_socks5(&self, address: SocketAddr) -> bool {
            address.port() == self.open_port
        }
    }

    #[test]
    fn prefers_the_tor_service_port() {
        let proxy = detect_with(&FixedProbe { open_port: 9050 }).unwrap();

        assert_eq!(proxy.url(), "socks5h://127.0.0.1:9050");
    }

    #[test]
    fn detects_the_tor_browser_port() {
        let proxy = detect_with(&FixedProbe { open_port: 9150 }).unwrap();

        assert_eq!(proxy.url(), "socks5h://127.0.0.1:9150");
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_proxy_for_https_is_reached_without_tls() {
        let nothing = Matcher::builder().build();
        // What hyper-util makes of `http=127.0.0.1:8080;https=127.0.0.1:8443`.
        let settings = Matcher::builder()
            .http("http://127.0.0.1:8080/")
            .https("https://127.0.0.1:8443/")
            .no("own.example")
            .build();
        let ordinary = |address| ordinary_https_proxy(&nothing, &settings, address);

        assert_eq!(
            ordinary("https://files.example/upload").as_deref(),
            Some("http://127.0.0.1:8443/")
        );
        assert_eq!(ordinary("http://files.example/upload"), None);
        assert_eq!(ordinary("https://own.example/upload"), None);
        assert_eq!(
            ordinary_https_proxy(&settings, &settings, "https://files.example/upload"),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_proxy_for_everything_says_itself_if_it_wants_tls() {
        let nothing = Matcher::builder().build();
        let settings = Matcher::builder().all("https://127.0.0.1:8443").build();

        for address in [
            "https://files.example/upload",
            "http://files.example/upload",
        ] {
            assert_eq!(ordinary_https_proxy(&nothing, &settings, address), None);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_proxy_for_https_comes_before_all_proxy() {
        let environment = || Matcher::builder().all("socks5h://127.0.0.1:1080");
        let settings = environment().https("https://127.0.0.1:8443/").build();

        assert_eq!(
            ordinary_https_proxy(
                &environment().build(),
                &settings,
                "https://files.example/upload"
            )
            .as_deref(),
            Some("http://127.0.0.1:8443/")
        );
    }
}
