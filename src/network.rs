//! Resolve one route and one TLS trust store before sending anything.
//! Diagnostics include only fixed labels. Never serialize raw settings or errors.
use std::{env, path::Path};

use serde::Serialize;
use ureq::{
    Proxy, ProxyProtocol,
    tls::{Certificate, RootCerts, TlsConfig},
};

use crate::error::{Error, Result};

const PROXY_CONFIG: Error = Error::new(
    78,
    "proxy_config",
    "Invalid or unsupported proxy. Use the operator's HTTP or HTTPS CONNECT settings. No request was sent.",
);
const CA_CONFIG: Error = Error::new(
    78,
    "ca_config",
    "Cannot load trusted roots. Check the approved SSL_CERT_FILE or SSL_CERT_DIR. Use absolute paths to PEM certificates.",
);

#[derive(Serialize)]
pub struct Diagnostics {
    pub proxy: &'static str,
    pub proxy_variable: Option<&'static str>,
    pub proxy_required: bool,
    pub trust_store: &'static str,
    pub tls_verification: bool,
}

pub struct Network {
    pub proxy: Option<Proxy>,
    pub tls: TlsConfig,
    pub info: Diagnostics,
}

impl Network {
    pub fn load() -> Result<Self> {
        let required = match env::var("ROYAL_CARIBBEAN_REQUIRE_PROXY").as_deref() {
            Ok("1") => true,
            Ok("0") | Err(env::VarError::NotPresent) => false,
            _ => {
                return Err(Error::new(
                    78,
                    "proxy_config",
                    "ROYAL_CARIBBEAN_REQUIRE_PROXY must be 1 or 0.",
                ));
            }
        };
        let (proxy_variable, proxy) = proxy_from_env(required)?;
        let (trust_store, roots) = trust_store(proxy.is_some())?;
        Self::build(proxy_variable, proxy, required, trust_store, roots)
    }

    #[cfg(test)]
    pub fn test_policy() -> Self {
        Self::build(None, None, false, "webpki", RootCerts::WebPki).unwrap()
    }

    fn build(
        proxy_variable: Option<&'static str>,
        proxy: Option<Proxy>,
        required: bool,
        trust_store: &'static str,
        roots: RootCerts,
    ) -> Result<Self> {
        let mode = match proxy.as_ref().map(Proxy::protocol) {
            Some(ProxyProtocol::Http) => "http_connect",
            Some(ProxyProtocol::Https) => "https_connect",
            Some(_) => return Err(PROXY_CONFIG),
            None => "direct",
        };
        Ok(Self {
            proxy,
            tls: TlsConfig::builder().root_certs(roots).build(),
            info: Diagnostics {
                proxy: mode,
                proxy_variable,
                proxy_required: required,
                trust_store,
                tls_verification: true,
            },
        })
    }
}

fn proxy_from_env(required: bool) -> Result<(Option<&'static str>, Option<Proxy>)> {
    // ureq's automatic discovery can silently discard an invalid proxy. Select
    // the HTTPS route explicitly so an error never becomes a direct connection.
    for name in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
        let Some(raw) = env::var_os(name) else {
            continue;
        };
        let value = raw.to_str().ok_or(PROXY_CONFIG)?;
        if value.is_empty() {
            continue;
        }
        let proxy = parse_proxy(value)?;
        for key in ["NO_PROXY", "no_proxy"] {
            if let Some(exclusions) = env::var_os(key)
                && excludes_provider(exclusions.to_str().ok_or(PROXY_CONFIG)?)
            {
                return Err(Error::new(
                    78,
                    "proxy_conflict",
                    "NO_PROXY conflicts with the CruiseMeter proxy route. Ask the network operator. No direct connection was attempted.",
                ));
            }
        }
        return Ok((Some(name), Some(proxy)));
    }
    if required {
        return Err(Error::new(
            78,
            "proxy_required",
            "A managed proxy is required. Check HTTPS_PROXY in the agent process. No request was sent.",
        ));
    }
    Ok((None, None))
}

fn parse_proxy(value: &str) -> Result<Proxy> {
    let (scheme, authority) = value.split_once("://").ok_or(PROXY_CONFIG)?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    if !matches!(scheme, "http" | "https")
        || authority.is_empty()
        || authority.contains(['/', '?', '#'])
        || authority.ends_with(':')
    {
        return Err(PROXY_CONFIG);
    }
    // Proxy-Authorization would cross the first hop in plaintext.
    if scheme == "http" && authority.contains('@') {
        return Err(Error::new(
            78,
            "proxy_config",
            "Refusing proxy credentials over plaintext HTTP. Ask the network operator for an approved secure configuration.",
        ));
    }
    let proxy = Proxy::new(value).map_err(|_| PROXY_CONFIG)?;
    let host_port = authority.rsplit('@').next().ok_or(PROXY_CONFIG)?;
    if proxy.host().is_empty()
        || proxy.port() == 0
        || (host_port != proxy.host() && proxy.uri().port_u16().is_none())
    {
        return Err(PROXY_CONFIG);
    }
    Ok(proxy)
}

// These are the only destinations. Stop on a conflicting exclusion instead of
// silently switching routes. No proxy bypass list is passed to the client.
fn excludes_provider(value: &str) -> bool {
    value.split(',').any(|entry| {
        let s = entry.trim().to_ascii_lowercase();
        let s = s.strip_suffix(":443").unwrap_or(&s).trim_end_matches('.');
        let domain = s.trim_start_matches("*.").trim_start_matches('.');
        s == "*"
            || ["api.cruisemeter.com", "cruisemeter.com"]
                .iter()
                .any(|host| {
                    *host == domain
                        || host
                            .strip_suffix(domain)
                            .is_some_and(|prefix| prefix.ends_with('.'))
                })
    })
}

fn trust_store(proxied: bool) -> Result<(&'static str, RootCerts)> {
    let file = env::var_os("SSL_CERT_FILE");
    let dirs = env::var_os("SSL_CERT_DIR");
    let source = match (file.is_some(), dirs.is_some()) {
        (true, true) => "SSL_CERT_FILE+SSL_CERT_DIR",
        (true, false) => "SSL_CERT_FILE",
        (false, true) => "SSL_CERT_DIR",
        (false, false) if proxied && cfg!(target_os = "linux") => "system",
        (false, false) => return Ok(("webpki", RootCerts::WebPki)),
    };
    let mut roots = Vec::new();
    if let Some(file) = &file {
        let path = Path::new(file);
        if !path.is_absolute() || !path.is_file() {
            return Err(CA_CONFIG);
        }
        add_roots(
            &mut roots,
            rustls_native_certs::load_certs_from_paths(Some(path), None),
            true,
        )?;
    }
    if let Some(dirs) = &dirs {
        for path in env::split_paths(dirs) {
            if !path.is_absolute() || !path.is_dir() {
                return Err(CA_CONFIG);
            }
            add_roots(
                &mut roots,
                rustls_native_certs::load_certs_from_paths(None, Some(&path)),
                true,
            )?;
        }
    }
    if file.is_none() && dirs.is_none() {
        let system = rustls_native_certs::load_native_certs();
        if system.certs.is_empty() && system.errors.is_empty() {
            // Minimal Linux images without a system store can still use bundled
            // public roots. This choice precedes the first TLS handshake.
            return Ok(("webpki", RootCerts::WebPki));
        }
        add_roots(&mut roots, system, false)?;
    }
    if roots.is_empty() {
        return Err(CA_CONFIG);
    }
    Ok((source, roots.into()))
}

// Validate each explicitly configured source independently. A valid directory
// must not hide an empty bundle, or vice versa.
fn add_roots(
    roots: &mut Vec<Certificate<'static>>,
    result: rustls_native_certs::CertificateResult,
    explicit: bool,
) -> Result<()> {
    let (valid, invalid) =
        rustls::RootCertStore::empty().add_parsable_certificates(result.certs.iter().cloned());
    if valid == 0 || (explicit && (invalid > 0 || !result.errors.is_empty())) {
        return Err(CA_CONFIG);
    }
    roots.extend(
        result
            .certs
            .iter()
            .map(|der| Certificate::from_der(der).to_owned()),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_valid_connect_routes() {
        for value in [
            "http://127.0.0.1:8080/",
            "https://proxy.example",
            "http://[::1]:3128",
        ] {
            let proxy = parse_proxy(value).unwrap();
            assert!(!proxy.resolve_target());
        }
        for value in [
            "bad",
            "socks5://host",
            "http://",
            "http://host:0",
            "http://host:99999",
            "http://host:bad",
            "http://host:",
            "http://user:secret@proxy",
            "http://host/some",
            "http://host?secret",
            "http://host#other",
        ] {
            assert!(parse_proxy(value).is_err(), "{value}");
        }
    }

    #[test]
    fn exclusions_cannot_select_a_direct_connection() {
        for excluded in [
            "*",
            ".CruiseMeter.COM",
            "x, *.cruisemeter.com:443",
            "api.cruisemeter.com",
        ] {
            assert!(excludes_provider(excluded));
        }
        for unrelated in [
            "",
            "localhost,127.0.0.1",
            "meter.com",
            ".example.com",
            "cruisemeter.com:80",
        ] {
            assert!(!excludes_provider(unrelated));
        }
    }
}
