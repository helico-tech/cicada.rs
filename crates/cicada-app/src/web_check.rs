//! The check that keeps web pages out of a node without tokens (ADR 0112). A page in a browser reaches a node in two
//! ways: with a request to the node's address, which names the page in `Origin` or `Sec-Fetch-Site`, and by DNS
//! rebinding, with a request to the page's own name, which `Host` then holds. The check refuses both by those headers.
//! It is no auth: a program sends the headers it likes.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::uri::Authority;
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use cicada::api::problem_types;

use crate::tokens::{for_log, problem};

const SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

/// The names of `--allowed-hosts`, which `Host` may hold besides the [local names](Self::is_local): lowercase and
/// without a dot at the end.
#[derive(Debug, Clone, Default)]
pub(crate) struct AllowedHosts(Arc<[String]>);

impl AllowedHosts {
    /// Parses names and IP addresses with commas between them.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        text.split(',').map(|entry| allowed_host(entry.trim())).collect::<Result<_, _>>().map(Self)
    }

    /// Whether a page from outside cannot make `host`, a host without its port, its own name: `localhost`, an IP
    /// address, a name without a dot, or one under `.localhost` or `.internal`. An allowed name is local too. One dot
    /// at the end is stripped, but `evil.` is refused: with the dot it is a top-level name, not one of the network.
    fn is_local(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        if let Some(address) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
            return address.parse::<Ipv6Addr>().is_ok();
        }
        let name = host.strip_suffix('.').unwrap_or(&host);
        name == "localhost"
            || name.ends_with(".localhost")
            || name.ends_with(".internal")
            || name.parse::<Ipv4Addr>().is_ok()
            || (!host.is_empty() && !host.contains('.'))
            || self.0.iter().any(|allowed| allowed == name)
    }
}

/// One entry of `--allowed-hosts`, as [`AllowedHosts`] compares it. An IP address passes without being allowed, and is
/// taken so that a list of every address of a node works.
fn allowed_host(entry: &str) -> Result<String, String> {
    let bare = entry.strip_prefix('[').and_then(|e| e.strip_suffix(']')).unwrap_or(entry);
    let name = entry.strip_suffix('.').unwrap_or(entry);
    let label =
        |label: &str| !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if bare.parse::<Ipv6Addr>().is_ok() || name.split('.').all(label) {
        Ok(name.to_ascii_lowercase())
    } else {
        Err(format!("'{entry}' is no host: give names such as node.example.com, without a scheme, a port or a *"))
    }
}

/// `router` behind the check, its fallback included.
pub(crate) fn guard(router: Router, allowed: AllowedHosts) -> Router {
    router.layer(middleware::from_fn_with_state(allowed, check))
}

async fn check(State(allowed): State<AllowedHosts>, request: Request, next: Next) -> Response {
    let Err(why) = local(&request, &allowed) else { return next.run(request).await };
    let path = request.uri().path().to_owned();
    tracing::debug!("Web page check: {} {} refused: {why}", for_log(request.method().as_str()), for_log(&path));
    problem(StatusCode::FORBIDDEN, problem_types::FORBIDDEN, "Forbidden", &why, path)
}

/// Why `request` may come from a web page; names the header.
fn local(request: &Request, allowed: &AllowedHosts) -> Result<(), String> {
    let headers = request.headers();
    let mut hosts: Vec<Authority> = Vec::new();
    for value in headers.get_all(header::HOST) {
        hosts.push(authority(value.as_bytes()).ok_or("the Host header holds no host")?);
    }
    if hosts.len() > 1 {
        return Err("two Host headers".to_owned());
    }
    // The `:authority` of HTTP/2, which needs no `Host`, or the host of an absolute request target.
    hosts.extend(request.uri().authority().cloned());
    if hosts.is_empty() {
        return Err("no Host header".to_owned());
    }
    if let Some(host) = hosts.iter().map(Authority::host).find(|host| !allowed.is_local(host)) {
        let hint = match allowed_host(host) {
            Ok(name) => format!("; serve --allowed-hosts {name} allows it"),
            Err(_) => String::new(),
        };
        return Err(format!("the Host header names '{host}', which is no local name{hint}"));
    }
    for origin in headers.get_all(header::ORIGIN) {
        if !hosts.iter().all(|host| same_origin(origin, host)) {
            return Err("the Origin header names another origin than the Host header".to_owned());
        }
    }
    if headers.get_all(SEC_FETCH_SITE).iter().any(|site| site == "cross-site") {
        return Err("the Sec-Fetch-Site header says that another site sent the request".to_owned());
    }
    Ok(())
}

/// The host and port in `value`, without a user.
fn authority(value: &[u8]) -> Option<Authority> {
    Authority::try_from(value).ok().filter(|authority| !authority.as_str().contains('@'))
}

/// Whether `origin` has the host and the port of `host`. The schemes are not compared, as a proxy before the node may
/// end TLS; a port left out is the one of the origin's scheme on both sides. `null` is no origin of the node.
fn same_origin(origin: &HeaderValue, host: &Authority) -> bool {
    let Some((scheme, rest)) = origin.to_str().ok().and_then(|o| o.split_once("://")) else { return false };
    let Some(origin) = authority(rest.as_bytes()) else { return false };
    let default = if scheme == "https" { 443 } else { 80 };
    let port = |authority: &Authority| authority.port_u16().unwrap_or(default);
    origin.host().eq_ignore_ascii_case(host.host()) && port(&origin) == port(host)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Version;

    use super::*;

    fn refusal(target: &str, headers: &[(&str, &str)], allowed: &str) -> Option<String> {
        let allowed = if allowed.is_empty() { AllowedHosts::default() } else { AllowedHosts::parse(allowed).unwrap() };
        let request = headers.iter().fold(Request::builder().uri(target), |r, (name, value)| r.header(*name, *value));
        local(&request.body(Body::empty()).unwrap(), &allowed).err()
    }

    #[test]
    fn a_name_that_public_dns_cannot_hold_is_local() {
        let local = [
            "localhost",
            "LocalHost:8080",
            "localhost.",
            "localhost.:8080",
            "app.localhost:8080",
            "127.0.0.1:8080",
            "127.0.0.2",
            "0.0.0.0:8080",
            "192.168.1.5:8080",
            "[::1]:8080",
            "[::1]",
            "[fe80::1]:8080",
            "actors:8080",
            "node-1",
            "host.docker.internal:8080",
            "host.docker.internal.",
        ];
        for host in local {
            assert_eq!(refusal("/", &[("host", host)], ""), None, "{host}");
        }
        let refused = [
            "evil.example",
            "evil.example:8080",
            "evil.example.",
            "evil.example.:8080",
            "evil.",
            "evil.:8080",
            "node.example.com",
            "mac.local",
            "localhost.evil.example",
            "127.0.0.1.evil.example",
            "internal.evil.example",
            "notlocalhost.example",
            "localhost..",
            "user@localhost",
            "localhost:8080@evil.example",
            "",
            ":8080",
            ".",
            "a b",
        ];
        for host in refused {
            let why = refusal("/", &[("host", host)], "").unwrap_or_else(|| panic!("{host:?} passed"));
            assert!(why.contains("Host header"), "{host:?}: {why}");
        }
    }

    #[test]
    fn a_refused_name_passes_once_it_is_allowed() {
        let why = refusal("/", &[("host", "Node.Example.com:8080")], "").unwrap();
        assert!(why.contains("--allowed-hosts node.example.com allows it"), "{why}");
        for host in ["node.example.com:8080", "NODE.example.com.", "mac.local"] {
            assert_eq!(refusal("/", &[("host", host)], "Node.Example.com., mac.local,[::1],::1,10.0.0.1"), None);
        }
        assert!(refusal("/", &[("host", "sub.node.example.com")], "node.example.com").is_some(), "no subdomain");
        for bad in ["", "a.example,", ",", "*", "*.example", "a..example", "a.example:80", "http://a.example", "a/b"] {
            assert!(AllowedHosts::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_request_has_one_host_and_the_target_counts_too() {
        assert_eq!(refusal("/", &[], "").as_deref(), Some("no Host header"));
        let twice = [("host", "localhost"), ("host", "localhost")];
        assert_eq!(refusal("/", &twice, "").as_deref(), Some("two Host headers"));
        assert!(refusal("http://evil.example/actors", &[("host", "localhost")], "").is_some());
        assert!(refusal("http://localhost/actors", &[("host", "evil.example")], "").is_some());
        assert_eq!(refusal("http://localhost/actors", &[("host", "localhost")], ""), None);
    }

    /// A host that turns on the feature `http2` of axum serves HTTP/2, whose requests have an `:authority` and may have
    /// no `Host`; hyper puts it in the URI.
    #[test]
    fn the_authority_of_http_2_counts_as_the_host() {
        let request = |uri: &str, origin: &str| {
            let request = Request::builder().version(Version::HTTP_2).uri(uri).header("origin", origin);
            local(&request.body(Body::empty()).unwrap(), &AllowedHosts::default()).err()
        };
        assert_eq!(request("http://localhost:8080/actors", "http://localhost:8080"), None);
        assert!(request("http://localhost:8080/actors", "https://evil.example").unwrap().contains("Origin"));
        assert!(request("http://evil.example/actors", "http://evil.example").unwrap().contains("'evil.example'"));
    }

    #[test]
    fn an_origin_is_that_of_the_host() {
        let with = |host: &str, origin: &str| refusal("/", &[("host", host), ("origin", origin)], "node.example.com");
        for (host, origin) in [
            ("localhost:8080", "http://localhost:8080"),
            ("LOCALHOST:8080", "http://localhost:8080"),
            ("[::1]:8080", "http://[::1]:8080"),
            ("localhost", "http://localhost"),
            ("localhost:80", "http://localhost"),
            ("node.example.com", "https://node.example.com"),
        ] {
            assert_eq!(with(host, origin), None, "{host} {origin}");
        }
        for (host, origin) in [
            ("localhost:8080", "https://evil.example"),
            ("localhost:8080", "http://localhost:5173"),
            ("localhost:8080", "http://localhost"),
            ("localhost:8080", "http://127.0.0.1:8080"),
            ("localhost:8080", "http://localhost:8080@evil.example"),
            ("localhost:8080", "null"),
            ("localhost:8080", ""),
        ] {
            assert!(with(host, origin).is_some_and(|why| why.contains("Origin header")), "{host} {origin}");
        }
        let two = [("host", "localhost"), ("origin", "http://localhost"), ("origin", "https://evil.example")];
        assert!(refusal("/", &two, "").is_some());
    }

    #[test]
    fn only_a_cross_site_fetch_is_refused() {
        for (site, passes) in [("none", true), ("same-origin", true), ("same-site", true), ("cross-site", false)] {
            assert_eq!(
                refusal("/", &[("host", "localhost"), ("sec-fetch-site", site)], "").is_none(),
                passes,
                "{site}"
            );
        }
    }
}
