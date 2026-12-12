//! The door's egress half (ADR 0097, part 7): an HTTP `CONNECT` proxy behind the run token for the hosts its config
//! lists, by name and port, without breaking TLS. It resolves each name itself and connects only to the addresses it
//! checked, so a name cannot resolve again to another address between the check and the connection.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{PROXY_AUTHENTICATE, PROXY_AUTHORIZATION};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hyper_util::rt::TokioIo;
use subtle::ConstantTimeEq;
use tokio::net::TcpStream;
use tokio::sync::OwnedSemaphorePermit;

use super::egress::{allowed, name_rule, normal_name};
use super::server::{CONNECT_TIMEOUT, Run, error, logged};

/// A future of the seam, boxed.
type Boxed<T> = Pin<Box<dyn Future<Output = io::Result<T>> + Send>>;

/// How the proxy resolves a name and connects to an address: the system's, or a test's.
#[derive(Clone)]
pub(super) struct Seam {
    resolve: Arc<dyn Fn(String, u16) -> Boxed<Vec<IpAddr>> + Send + Sync>,
    connect: Arc<dyn Fn(SocketAddr) -> Boxed<TcpStream> + Send + Sync>,
}

impl Seam {
    /// The system's resolver and TCP.
    pub(super) fn system() -> Seam {
        Seam::new(
            // The name as absolute, with its trailing dot, so the resolver's search domains (such as Kubernetes'
            // `<ns>.svc.cluster.local` with `ndots:5`) are never tried before it.
            |name, port| async move {
                let absolute = format!("{name}.");
                Ok(tokio::net::lookup_host((absolute.as_str(), port)).await?.map(|address| address.ip()).collect())
            },
            TcpStream::connect,
        )
    }

    /// A seam of `resolve` and `connect`.
    pub(super) fn new<R, RF, C, CF>(resolve: R, connect: C) -> Seam
    where
        R: Fn(String, u16) -> RF + Send + Sync + 'static,
        RF: Future<Output = io::Result<Vec<IpAddr>>> + Send + 'static,
        C: Fn(SocketAddr) -> CF + Send + Sync + 'static,
        CF: Future<Output = io::Result<TcpStream>> + Send + 'static,
    {
        Seam {
            resolve: Arc::new(move |name, port| Box::pin(resolve(name, port))),
            connect: Arc::new(move |address| Box::pin(connect(address))),
        }
    }
}

/// An answer the proxy made itself: its status, the rule it counts under (none for one it does not count), the name
/// or address it lists among the refused hosts, and why.
struct Denied {
    status: StatusCode,
    rule: Option<&'static str>,
    host: Option<String>,
    message: String,
}

impl Denied {
    fn new(status: StatusCode, rule: Option<&'static str>, message: impl Into<String>) -> Self {
        Denied { status, rule, host: None, message: message.into() }
    }

    fn host(mut self, host: Option<String>) -> Self {
        self.host = host;
        self
    }
}

/// A `CONNECT`: the token, the target, a tunnel's place, the name's allowed addresses and a connection to one of them,
/// answered `200` and relayed both ways in a task of its own; or a refusal. One line on stderr: a refusal's at once, a
/// tunnel's at its end.
pub(super) async fn connect(run: &Arc<Run>, mut request: Request) -> Response {
    let target = request.uri().authority().map_or_else(String::new, |authority| authority.as_str().to_owned());
    // The target as it is once it is a name and a port the rule passes, else escaped and cut.
    let shown = logged(&target, Target::parse(request.uri()).is_ok_and(|target| target.name.is_some()));
    run.account(|ledger| {
        ledger.usage.egress_mut();
    });
    let upgrade = hyper::upgrade::on(&mut request);
    let (parts, _) = request.into_parts();
    let (upstream, place) = match open(run, &parts).await {
        Ok(opened) => opened,
        Err(denied) => {
            run.account(|ledger| {
                if let Some(rule) = denied.rule {
                    ledger.refuse(rule);
                }
                if let Some(host) = &denied.host {
                    ledger.usage.egress_mut().refuse(host);
                }
            });
            eprintln!("cicada-sandbox door: CONNECT {shown} {}", denied.status.as_u16());
            let mut response = error(denied.status, kind(denied.status), &denied.message);
            if denied.status == StatusCode::PROXY_AUTHENTICATION_REQUIRED {
                response.headers_mut().insert(PROXY_AUTHENTICATE, HeaderValue::from_static(r#"Basic realm="door""#));
            }
            return response;
        }
    };
    run.account(|ledger| {
        let egress = ledger.usage.egress_mut();
        egress.tunnels = egress.tunnels.saturating_add(1);
    });
    tokio::spawn(tunnel(run.clone(), upgrade, upstream, place, shown));
    Response::new(Body::empty())
}

/// The error type of a refusal's body, as the API names it.
fn kind(status: StatusCode) -> &'static str {
    match status {
        StatusCode::PROXY_AUTHENTICATION_REQUIRED => "authentication_error",
        StatusCode::FORBIDDEN => "permission_error",
        _ => "api_error",
    }
}

/// A request in absolute form, such as `GET http://example.com/`: refused, as plain HTTP is not let through.
pub(super) fn plain_http(run: &Run, request: &Request) -> Response {
    run.account(|ledger| ledger.refuse("egressPlainHttp"));
    let method = request.method().as_str();
    eprintln!("cicada-sandbox door: {} {} 403", logged(method, false), logged(&request.uri().to_string(), false));
    let message = "the door refuses: plain HTTP is not let through; use https through CONNECT";
    error(StatusCode::FORBIDDEN, "permission_error", message)
}

/// The checks of a `CONNECT`, in order, and the connection: the upstream's stream and the tunnel's place.
async fn open(run: &Run, request: &Parts) -> Result<(TcpStream, OwnedSemaphorePermit), Denied> {
    let door = &run.door;
    match authorised(&door.file().token, &request.headers) {
        None => {
            let message = "the door's proxy needs the run token as the password of Proxy-Authorization: Basic";
            return Err(Denied::new(StatusCode::PROXY_AUTHENTICATION_REQUIRED, None, message));
        }
        Some(false) => {
            let message = "the run token is wrong";
            return Err(Denied::new(StatusCode::PROXY_AUTHENTICATION_REQUIRED, Some("egressToken"), message));
        }
        Some(true) => {}
    }
    if *run.stopping.borrow() {
        return Err(Denied::new(StatusCode::SERVICE_UNAVAILABLE, Some("stopping"), "the door is stopping"));
    }
    let forbidden = |message: String| Denied::new(StatusCode::FORBIDDEN, Some("egressHost"), message);
    let target = Target::parse(&request.uri).map_err(|listed| {
        forbidden("the door refuses: the target is not a host name and a port".to_owned()).host(listed)
    })?;
    let Some(name) = target.name else {
        let message = format!("the door refuses: the target {} is an IP address, not a host name", target.shown);
        return Err(forbidden(message).host(Some(target.shown)));
    };
    let entries: Vec<_> = door.file().egress.iter().filter(|entry| entry.matches(&name, target.port)).collect();
    if entries.is_empty() {
        let message = format!("the door refuses: {name}:{} is not a host the run may reach", target.port);
        return Err(forbidden(message).host(Some(name)));
    }
    let private = entries.iter().any(|entry| entry.private);
    let place = run.tunnels.clone().try_acquire_owned().map_err(|_| {
        let message = format!("the door has {} tunnels open, the most it keeps", super::TUNNELS);
        Denied::new(StatusCode::SERVICE_UNAVAILABLE, Some("egressBusy"), message)
    })?;
    let resolved = tokio::time::timeout(CONNECT_TIMEOUT, (door.seam().resolve)(name.clone(), target.port)).await;
    let addresses = match resolved {
        Ok(Ok(addresses)) if !addresses.is_empty() => addresses,
        _ => {
            let message = format!("the door cannot resolve {name}");
            return Err(Denied::new(StatusCode::BAD_GATEWAY, None, message));
        }
    };
    let allowed: Vec<IpAddr> = addresses.into_iter().filter(|address| allowed(*address, private)).collect();
    if allowed.is_empty() {
        let message = format!("the door refuses: {name} has no address the run may reach");
        return Err(Denied::new(StatusCode::FORBIDDEN, Some("egressPrivate"), message).host(Some(name)));
    }
    // Each attempt has its own time-out, so an address that drops packets leaves the next its whole time.
    for address in allowed.into_iter().take(CONNECT_ADDRESSES) {
        let attempt = (door.seam().connect)(SocketAddr::new(address, target.port));
        if let Ok(Ok(stream)) = tokio::time::timeout(CONNECT_TIMEOUT, attempt).await {
            return Ok((stream, place));
        }
    }
    let port = target.port;
    let message =
        format!("the door cannot connect to {name}:{port}: no allowed address answered in {CONNECT_TIMEOUT:?}");
    Err(Denied::new(StatusCode::GATEWAY_TIMEOUT, None, message))
}

/// The most allowed addresses of a name the proxy tries, in the order they resolved.
const CONNECT_ADDRESSES: usize = 3;

/// Whether `headers` carry the run token as the password of `Proxy-Authorization: Basic`, with any user name, on
/// every such header they have; none without one. Compared in constant time.
fn authorised(token: &str, headers: &HeaderMap) -> Option<bool> {
    let mut seen = false;
    for value in headers.get_all(PROXY_AUTHORIZATION) {
        seen = true;
        let password = value.to_str().ok().and_then(|value| {
            let (scheme, credentials) = value.trim().split_once(' ')?;
            let decoded = STANDARD.decode(credentials.trim()).ok().filter(|_| scheme.eq_ignore_ascii_case("basic"))?;
            let at = decoded.iter().position(|byte| *byte == b':')?;
            Some(decoded[at + 1..].to_vec())
        });
        match password {
            Some(password) if bool::from(password.ct_eq(token.as_bytes())) => {}
            _ => return Some(false),
        }
    }
    seen.then_some(true)
}

/// The target of a `CONNECT`: its name, lowercase without a trailing dot, or none for an IP address, and its port.
struct Target {
    name: Option<String>,
    /// The name, or the IP address as it is written.
    shown: String,
    port: u16,
}

impl Target {
    /// The target of `uri`, `name:port` or `ip:port`; `Err` with the name to list among the refused hosts, when the
    /// name passes the rule or is an IP address, for one that is not.
    fn parse(uri: &Uri) -> Result<Target, Option<String>> {
        let authority = uri.authority().filter(|_| uri.scheme().is_none()).ok_or(None)?;
        let host = authority.host();
        let address = host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().ok();
        let listed = match address {
            Some(address) => Some(address.to_string()),
            None => Some(normal_name(host)).filter(|name| name_rule(name).is_ok()),
        };
        if authority.as_str().contains('@') {
            return Err(None);
        }
        let port = authority.port_u16().filter(|port| *port > 0).ok_or_else(|| listed.clone())?;
        match (address, listed) {
            (Some(_), Some(shown)) => Ok(Target { name: None, shown, port }),
            (None, Some(name)) => Ok(Target { name: Some(name.clone()), shown: name, port }),
            (_, None) => Err(None),
        }
    }
}

/// A tunnel: once the client's connection is upgraded, its bytes and the upstream's are relayed both ways, unread,
/// until either side closes or the door's stop cuts it after its grace. Holds its place until it ends.
async fn tunnel(
    run: Arc<Run>,
    upgrade: hyper::upgrade::OnUpgrade,
    mut upstream: TcpStream,
    place: OwnedSemaphorePermit,
    shown: String,
) {
    let mut cut = run.cut.clone();
    let relayed = async {
        let mut client = TokioIo::new(upgrade.await.map_err(io::Error::other)?);
        tokio::io::copy_bidirectional(&mut client, &mut upstream).await
    };
    let end = tokio::select! {
        relayed = relayed => match relayed {
            Ok((sent, received)) => format!("sent={sent} received={received}"),
            Err(why) => format!("ended: {why}"),
        },
        _ = cut.wait_for(|cut| *cut) => "cut at the stop".to_owned(),
    };
    eprintln!("cicada-sandbox door: CONNECT {shown} 200 {end}");
    drop(place);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basic(user_and_password: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        let value = format!("Basic {}", STANDARD.encode(user_and_password));
        headers.append(PROXY_AUTHORIZATION, HeaderValue::from_str(&value).unwrap());
        headers
    }

    #[test]
    fn the_token_is_the_password_of_basic_with_any_user() {
        assert_eq!(authorised("t0k", &HeaderMap::new()), None);
        assert_eq!(authorised("t0k", &basic("run:t0k")), Some(true));
        assert_eq!(authorised("t0k", &basic(":t0k")), Some(true));
        assert_eq!(authorised("t:0k", &basic("run:t:0k")), Some(true));
        assert_eq!(authorised("t0k", &basic("run:t0kk")), Some(false));
        assert_eq!(authorised("t0k", &basic("t0k")), Some(false), "no colon");
        let mut bearer = HeaderMap::new();
        bearer.append(PROXY_AUTHORIZATION, HeaderValue::from_static("Bearer t0k"));
        assert_eq!(authorised("t0k", &bearer), Some(false));
        let mut lower = HeaderMap::new();
        let value = format!("basic {}", STANDARD.encode("run:t0k"));
        lower.append(PROXY_AUTHORIZATION, HeaderValue::from_str(&value).unwrap());
        assert_eq!(authorised("t0k", &lower), Some(true));
        let mut two = basic("run:t0k");
        two.append(PROXY_AUTHORIZATION, HeaderValue::from_static("Basic !!!"));
        assert_eq!(authorised("t0k", &two), Some(false), "every header carries it");
    }

    fn target(text: &str) -> Result<(Option<String>, String, u16), Option<String>> {
        let uri: Uri = text.parse().unwrap();
        Target::parse(&uri).map(|target| (target.name, target.shown, target.port))
    }

    #[test]
    fn a_target_is_a_name_or_an_address_with_a_port() {
        assert_eq!(
            target("Registry.NPMJS.org.:443"),
            Ok((Some("registry.npmjs.org".into()), "registry.npmjs.org".into(), 443))
        );
        assert_eq!(target("10.0.0.5:443"), Ok((None, "10.0.0.5".into(), 443)));
        assert_eq!(target("[::1]:8443"), Ok((None, "::1".into(), 8443)));
        assert_eq!(target("example.com"), Err(Some("example.com".into())), "no port");
        assert_eq!(target("example.com:0"), Err(Some("example.com".into())));
        assert_eq!(target("bad_name.com:443"), Err(None));
        assert_eq!(target("user@example.com:443"), Err(None));
        assert_eq!(target("http://example.com:443/"), Err(None));
    }
}
