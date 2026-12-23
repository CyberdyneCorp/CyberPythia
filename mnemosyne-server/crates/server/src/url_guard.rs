//! Refuses outbound URLs that could reach internal services, such as the cloud metadata
//! endpoint.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

use url::{Host, Url};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum UnsafeUrl {
    #[error("not a URL with a host: '{0}'")]
    Malformed(String),
    #[error("URL must use https: '{0}'")]
    NotHttps(String),
    #[error("localhost is not an allowed host: '{0}'")]
    Localhost(String),
    #[error("URL host resolves to a blocked address {address}: '{url}'")]
    BlockedAddress { address: IpAddr, url: String },
}

/// Check that `url` is an https URL of a public host.
///
/// `allow_localhost` (development only) also accepts localhost, with http or https. A name
/// that cannot be resolved is accepted, so that a missing network does not block a start.
pub fn check_public_https(url: &str, allow_localhost: bool) -> Result<(), UnsafeUrl> {
    let malformed = || UnsafeUrl::Malformed(url.to_owned());
    let parsed = Url::parse(url).map_err(|_| malformed())?;
    let host = parsed.host().ok_or_else(malformed)?;
    let is_local = is_localhost(&host);

    let may_use_http = allow_localhost && is_local && parsed.scheme() == "http";
    if parsed.scheme() != "https" && !may_use_http {
        return Err(UnsafeUrl::NotHttps(url.to_owned()));
    }
    if is_local {
        return if allow_localhost { Ok(()) } else { Err(UnsafeUrl::Localhost(url.to_owned())) };
    }
    match addresses(&host).into_iter().find(|address| !is_public(*address)) {
        Some(address) => Err(UnsafeUrl::BlockedAddress { address, url: url.to_owned() }),
        None => Ok(()),
    }
}

/// Whether a link received from `base` may be followed with the credentials for `base`.
pub fn is_same_origin(link: &str, base: &str) -> bool {
    match (Url::parse(link), Url::parse(base)) {
        (Ok(link), Ok(base)) => link.origin().is_tuple() && link.origin() == base.origin(),
        _ => false,
    }
}

fn is_localhost(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    }
}

fn addresses(host: &Host<&str>) -> Vec<IpAddr> {
    match host {
        Host::Domain(name) => (*name, 443)
            .to_socket_addrs()
            .map(|found| found.map(|socket| socket.ip()).collect())
            .unwrap_or_default(),
        Host::Ipv4(ip) => vec![IpAddr::V4(*ip)],
        Host::Ipv6(ip) => vec![IpAddr::V6(*ip)],
    }
}

fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let is_benchmark = a == 198 && (b == 18 || b == 19);
    let is_protocol_assignment = [a, b, c] == [192, 0, 0];
    !(a == 0
        || a >= 224 // multicast and reserved
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_documentation()
        || is_benchmark
        || is_protocol_assignment)
}

/// Only global unicast (2000::/3), without the ranges inside it that are not public hosts.
/// This also refuses IPv4 addresses written as IPv6.
fn is_public_v6(ip: Ipv6Addr) -> bool {
    let [first, second, ..] = ip.segments();
    let is_protocol_assignment = first == 0x2001 && second < 0x0200;
    let is_documentation = first == 0x2001 && second == 0x0db8;
    let is_6to4 = first == 0x2002;
    first & 0xe000 == 0x2000 && !is_protocol_assignment && !is_documentation && !is_6to4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses_are_accepted() {
        for url in ["https://140.82.112.3/repos", "https://[2606:4700::1111]/", "https://8.8.8.8/"]
        {
            assert_eq!(check_public_https(url, false), Ok(()), "{url}");
        }
        assert_eq!(check_public_https("https://does-not-exist.invalid/", false), Ok(()));
    }

    #[test]
    fn internal_or_insecure_urls_are_refused() {
        for url in [
            "http://api.github.com",
            "http://internal-service/hook",
            "https://169.254.169.254/latest/meta-data/",
            "https://127.0.0.1/",
            "https://2130706433/",
            "https://10.0.0.5/",
            "https://192.168.1.1/",
            "https://172.16.0.1/",
            "https://0.0.0.0/",
            "https://224.0.0.1/",
            "https://localhost/",
            "https://localhost./",
            "https://api.localhost/",
            "https://[::1]/",
            "https://[::ffff:10.0.0.5]/",
            "https://[::ffff:127.0.0.1]/",
            "https://[fd00::1]/",
            "https://[fe80::1]/",
            "https://[64:ff9b::a00:5]/",
            "ftp://example.com/",
            "https:///",
            "not a url",
        ] {
            assert!(check_public_https(url, false).is_err(), "{url}");
        }
    }

    #[test]
    fn localhost_is_accepted_only_when_asked_for() {
        for url in ["http://localhost:8000/hook", "http://127.0.0.1:9000/hook", "https://[::1]/"] {
            assert!(check_public_https(url, false).is_err(), "{url}");
            assert_eq!(check_public_https(url, true), Ok(()), "{url}");
        }
        assert!(check_public_https("https://169.254.169.254/", true).is_err());
        assert!(check_public_https("http://10.0.0.5/", true).is_err());
    }

    #[test]
    fn links_are_followed_only_within_the_same_origin() {
        let base = "https://api.github.com";
        assert!(is_same_origin("https://api.github.com/repositories?page=2", base));
        for link in [
            "https://evil.example/repos?page=2",
            "https://api.github.com.evil.example/",
            "https://api.github.com@evil.example/",
            "https://169.254.169.254/latest",
            "http://api.github.com/repos?page=2",
            "https://api.github.com:8443/x",
            "/repos?page=2",
        ] {
            assert!(!is_same_origin(link, base), "{link}");
        }
    }
}
