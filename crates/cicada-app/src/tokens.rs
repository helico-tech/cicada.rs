//! Scoped bearer tokens for `serve` (ADR 0087, ADR 0090): the lines of `App::tokens`, parsed once at the start, and
//! the check that wraps the API. A line is `<scope> sha256:<64 hex digits>`; a presented token is hashed with SHA-256
//! and compared with every stored hash in constant time. A `worker` token reaches the routes a worker needs
//! ([`WORKER_ROUTES`]), an `operator` token every route, and `GET /health` needs none; the route lists are
//! `cicada-axum`'s, which also give the OpenAPI document its scopes. A route is matched by its method and its route template, also under a prefix a host
//! nests the API under; a request that matches no route needs `operator`.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use cicada::api::{Problem, problem_types};
use cicada_axum::{FLOW_ROUTES, OPEN_ROUTES, Scope, WORKER_ROUTES};
use sha2::{Digest, Sha256};
use subtle::{Choice, ConstantTimeEq};

use crate::AppError;

/// The shortest token the check hashes: shorter ones are refused unhashed, so a weak token never works.
const MIN_TOKEN_CHARS: usize = 32;

/// How `serve` is protected (ADR 0090): it starts only with one of these.
#[derive(Debug)]
pub(crate) enum Auth {
    /// The tokens of `App::tokens`, checked on the API; a layer of a host that called `App::host_auth` runs as well.
    Tokens(Tokens),
    /// No token check: a layer of the host authenticates (`App::host_auth`).
    Host,
    /// No auth: the operator opted out with `--no-auth` or `CICADA_NO_AUTH=true`.
    Off,
}

/// The function of `App::tokens_with`.
pub(crate) type TokensFn = Box<dyn FnOnce() -> anyhow::Result<String> + Send>;

/// Where the host's tokens come from: the lines of `App::tokens`, or the function of `App::tokens_with`, which only
/// [`Self::load`] calls.
pub(crate) enum HostTokens {
    Lines(String),
    With(TokensFn),
}

impl HostTokens {
    /// The method of `App` that gave them, for errors.
    pub(crate) fn method(&self) -> &'static str {
        match self {
            Self::Lines(_) => "App::tokens",
            Self::With(_) => "App::tokens_with",
        }
    }

    /// The tokens: the function called once, then the lines parsed. An error of the function is a failure (exit code
    /// 1); a bad line is a usage error that names the method and the line's number, never its text.
    pub(crate) fn load(self) -> Result<Tokens, AppError> {
        let method = self.method();
        let text = match self {
            Self::Lines(text) => text,
            Self::With(f) => f().map_err(AppError::Failed)?,
        };
        Tokens::parse(&text).map_err(|e| AppError::Usage(format!("{method}: {e}")))
    }
}

/// The hashes of the lines of `App::tokens`, with their scopes.
pub(crate) struct Tokens {
    entries: Vec<([u8; 32], Scope)>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (workers, operators) = self.counts();
        f.debug_struct("Tokens").field("worker", &workers).field("operator", &operators).finish()
    }
}

impl Tokens {
    /// Parses lines of tokens. An error names a line by its number, never quoting it; lines that hold no token are an
    /// error too.
    fn parse(text: &str) -> Result<Self, String> {
        let mut entries: Vec<([u8; 32], Scope, usize)> = Vec::new();
        for (at, line) in text.lines().enumerate() {
            let number = at + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [scope, hash] = fields[..] else {
                return Err(format!("line {number}: expected `<scope> sha256:<64 hex digits>`"));
            };
            let scope = match scope {
                "worker" => Scope::Worker,
                "operator" => Scope::Operator,
                _ => return Err(format!("line {number}: the scope is not worker or operator")),
            };
            let digest = hash.strip_prefix("sha256:").and_then(hex_digest).ok_or_else(|| {
                format!(
                    "line {number}: the hash is not `sha256:` and 64 hex digits (put the token's hash, not the token)"
                )
            })?;
            if let Some((_, _, first)) = entries.iter().find(|(d, _, _)| *d == digest) {
                return Err(format!("line {number}: the hash of line {first} again"));
            }
            entries.push((digest, scope, number));
        }
        if entries.is_empty() {
            return Err("it lists no tokens".to_owned());
        }
        Ok(Self { entries: entries.into_iter().map(|(digest, scope, _)| (digest, scope)).collect() })
    }

    /// The number of worker and of operator tokens.
    fn counts(&self) -> (usize, usize) {
        let workers = self.entries.iter().filter(|(_, s)| *s == Scope::Worker).count();
        (workers, self.entries.len() - workers)
    }

    /// The scope of `token`: its SHA-256 compared with every stored hash in constant time, without stopping at a match.
    fn scope_of(&self, token: &str) -> Option<Scope> {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let (mut worker, mut operator) = (Choice::from(0), Choice::from(0));
        for (stored, scope) in &self.entries {
            let equal = digest.ct_eq(stored);
            match scope {
                Scope::Worker => worker |= equal,
                Scope::Operator => operator |= equal,
            }
        }
        if bool::from(operator) {
            Some(Scope::Operator)
        } else if bool::from(worker) {
            Some(Scope::Worker)
        } else {
            None
        }
    }
}

/// 32 bytes from 64 hex digits of either case.
fn hex_digest(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut digest = [0u8; 32];
    for (byte, pair) in digest.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(digest)
}

/// Logs how the API is protected: the counts of the token check, that the host authenticates, or, as a warning on
/// loopback too, that `--no-auth` leaves it open to every program. `dev` says itself that it has no tokens, so there it
/// is a warning only when other machines can reach the address.
pub(crate) fn log_start(auth: &Auth, listen: SocketAddr, dev: bool) {
    match auth {
        Auth::Off if dev && listen.ip().is_loopback() => {}
        Auth::Off if dev => tracing::warn!(
            "Dev mode checks no tokens: every program that reaches {listen}, on other machines too, can use the API"
        ),
        Auth::Tokens(tokens) => {
            let (workers, operators) = tokens.counts();
            tracing::info!("API token check on: {workers} worker, {operators} operator tokens");
        }
        Auth::Host => tracing::info!("API token check off: the host authenticates"),
        Auth::Off => tracing::warn!(
            "API token check off (--no-auth): every program that reaches {listen} can use the API; only requests of web \
             pages are refused"
        ),
    }
}

/// `api`, the routes of `cicada-axum`, behind the token check.
pub(crate) fn guard(api: Router, tokens: &Arc<Tokens>) -> Router {
    api.layer(middleware::from_fn_with_state((tokens.clone(), needs as Needs), check))
}

/// A router of `App::routes` behind the token check: the routes of flow runs take a `worker` token, and every other one
/// needs `operator`.
pub(crate) fn guard_merged(routes: Router, tokens: &Arc<Tokens>) -> Router {
    routes.layer(middleware::from_fn_with_state((tokens.clone(), needs_merged as Needs), check))
}

/// The scope that a request needs, by its method and the route template that axum matched.
type Needs = fn(&Method, Option<&str>) -> Option<Scope>;

/// [`needs`] of a route merged with `App::routes`. A host's own route can end as a worker or an open route of the API
/// does, such as `/tenants/health`, so only the templates of [`FLOW_ROUTES`] count here, under a prefix too.
fn needs_merged(method: &Method, matched: Option<&str>) -> Option<Scope> {
    let is_flow = |t: &str| FLOW_ROUTES.iter().any(|(m, flow)| m == method && t.ends_with(flow));
    Some(if matched.is_some_and(is_flow) { Scope::Worker } else { Scope::Operator })
}

/// The scope a request needs: none for an open route, `worker` for a worker route, else `operator`. `matched` is the
/// route template axum matched, with any prefix a host nests the API under; `None` (no route) needs `operator`.
///
/// The suffix match cannot take another route of the API for a worker or open one: no other template of the API ends
/// with one of theirs. A host's prefix can join with a shorter template to look like one, such as the prefix
/// `/actors/{type}/{key}` with `GET /messages`, which reads as the worker's `POST /actors/{type}/{key}/messages`; that
/// is harmless because the method must match too, and no route of the API that ends a worker or open template has that
/// template's method. Tests check both.
fn needs(method: &Method, matched: Option<&str>) -> Option<Scope> {
    let Some(matched) = matched else { return Some(Scope::Operator) };
    let is = |routes: &[(Method, &str)]| routes.iter().any(|(m, t)| m == method && matched.ends_with(t));
    if is(&OPEN_ROUTES) {
        None
    } else if is(&WORKER_ROUTES) {
        Some(Scope::Worker)
    } else {
        Some(Scope::Operator)
    }
}

/// Why a request has no known token; holds neither the header nor the token.
fn bearer_token(request: &Request) -> Result<&str, &'static str> {
    let mut headers = request.headers().get_all(header::AUTHORIZATION).iter();
    let (Some(value), None) = (headers.next(), headers.next()) else {
        return Err(if request.headers().contains_key(header::AUTHORIZATION) {
            "Two Authorization headers"
        } else {
            "No Authorization header"
        });
    };
    let (scheme, token) = value.to_str().ok().and_then(|v| v.split_once(' ')).ok_or("Not a bearer token")?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Err("Not a bearer token");
    }
    let token = token.trim();
    if token.chars().count() < MIN_TOKEN_CHARS {
        return Err("Unknown bearer token");
    }
    Ok(token)
}

/// The check: `401` without a known token, `403` for a known token whose scope lacks the route.
async fn check(State((tokens, needs)): State<(Arc<Tokens>, Needs)>, request: Request, next: Next) -> Response {
    let matched = request.extensions().get::<MatchedPath>().map(|m| m.as_str().to_owned());
    let Some(needed) = needs(request.method(), matched.as_deref()) else { return next.run(request).await };
    let path = request.uri().path().to_owned();
    let scope = match bearer_token(&request) {
        Ok(token) => tokens.scope_of(token).ok_or("Unknown bearer token"),
        Err(why) => Err(why),
    };
    match (scope, needed) {
        (Ok(Scope::Operator), _) | (Ok(Scope::Worker), Scope::Worker) => next.run(request).await,
        (Ok(Scope::Worker), Scope::Operator) => {
            tracing::debug!("API token check: {} {path} needs the operator scope", request.method());
            problem(StatusCode::FORBIDDEN, problem_types::FORBIDDEN, "Forbidden", "needs the operator scope", path)
        }
        (Err(why), _) => {
            tracing::debug!("API token check: {} {path} refused: {why}", request.method());
            let mut response =
                problem(StatusCode::UNAUTHORIZED, problem_types::UNAUTHORIZED, "Unauthorized", why, path);
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer realm=\"cicada\""));
            response
        }
    }
}

/// A problem document that a check of `serve` answers with.
pub(crate) fn problem(status: StatusCode, problem_type: &str, title: &str, detail: &str, path: String) -> Response {
    let body = Problem {
        problem_type: problem_type.to_owned(),
        title: title.to_owned(),
        status: status.as_u16(),
        detail: Some(detail.to_owned()),
        instance: Some(path),
    };
    let json = serde_json::to_vec(&body).expect("a problem serializes");
    (status, [(header::CONTENT_TYPE, cicada_axum::PROBLEM_JSON)], json).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `dev` says by itself that it checks no tokens; the log warns of it only when other machines can reach the node.
    #[test]
    fn dev_warns_only_beyond_loopback() {
        #[derive(Clone, Default)]
        struct Log(Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
        tracing::subscriber::with_default(subscriber, || {
            log_start(&Auth::Off, "127.0.0.1:8080".parse().unwrap(), true);
            log_start(&Auth::Off, "0.0.0.0:8080".parse().unwrap(), true);
        });
        let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.contains("WARN") && text.contains("every program that reaches 0.0.0.0:8080"), "{text}");
    }

    const WORKER_HASH: &str = "sha256:9F86D081884C7D659A2FEAA0C55AD015A3BF4F1B2B0B822CD15D6C15B0F00A08";
    const OPERATOR_HASH: &str = "sha256:60303ae22b998861bce3b28f33eec1be758a213c86c93c076dbe9f558c11c752";

    fn hash_of(token: &str) -> String {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        format!("sha256:{}", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    fn parse(text: &str) -> Result<Tokens, String> {
        HostTokens::Lines(text.to_owned()).load().map_err(|e| e.to_string())
    }

    #[test]
    fn good_lines_with_comments_and_upper_case_hex() {
        let text = format!("# the VM workers\nworker {WORKER_HASH}\n\n  # ops\noperator   {OPERATOR_HASH}  \n");
        let tokens = parse(&text).unwrap();
        assert_eq!(tokens.counts(), (1, 1));
        assert_eq!(tokens.scope_of("test"), Some(Scope::Worker), "upper-case hex of sha256(\"test\")");
        assert_eq!(tokens.scope_of("test2"), Some(Scope::Operator));
        assert_eq!(tokens.scope_of("other"), None);
    }

    #[test]
    fn each_refusal_names_its_line_and_never_its_text() {
        let plain = "a".repeat(64);
        let cases = [
            (format!("worker {plain}"), "line 1:"),
            (format!("# c\nworker sha256:{}", "g".repeat(64)), "line 2:"),
            (format!("worker {}", &WORKER_HASH[..70]), "line 1:"),
            (format!("admin {WORKER_HASH}"), "line 1:"),
            (format!("worker {WORKER_HASH} extra"), "line 1:"),
            (format!("worker {WORKER_HASH}\noperator {}", WORKER_HASH.to_lowercase()), "line 2: the hash of line 1"),
            (plain.clone(), "line 1:"),
            ("# nothing\n\n".to_owned(), "no tokens"),
        ];
        for (text, expected) in cases {
            let error = parse(&text).unwrap_err();
            assert!(error.starts_with("App::tokens: ") && error.contains(expected), "{error} for {text:?}");
            assert!(!error.contains(&plain) && !error.contains("admin") && !error.contains("ggg"), "{error}");
            assert!(!error.to_lowercase().contains(&WORKER_HASH[7..].to_lowercase()), "{error}");
        }
    }

    #[test]
    fn a_plain_hex_token_without_the_prefix_is_refused() {
        let token = "0123456789abcdef".repeat(4);
        let error = parse(&format!("worker {token}")).unwrap_err();
        assert!(error.contains("line 1") && error.contains("sha256:") && !error.contains(&token), "{error}");
    }

    #[test]
    fn the_scope_follows_the_stored_hash() {
        let token = "t".repeat(MIN_TOKEN_CHARS);
        let tokens = parse(&format!("operator {}", hash_of(&token))).unwrap();
        assert_eq!(tokens.scope_of(&token), Some(Scope::Operator));
    }

    #[test]
    fn needs_matches_method_and_template_also_under_a_prefix() {
        assert_eq!(needs(&Method::GET, Some("/health")), None);
        assert_eq!(needs(&Method::GET, Some("/api/health")), None);
        assert_eq!(needs(&Method::HEAD, Some("/health")), None, "a HEAD probe");
        assert_eq!(needs(&Method::HEAD, Some("/actors")), Some(Scope::Operator));
        assert_eq!(needs(&Method::POST, Some("/leases")), Some(Scope::Worker));
        assert_eq!(needs(&Method::POST, Some("/api/leases")), Some(Scope::Worker));
        assert_eq!(needs(&Method::GET, Some("/api/actors/{type}/{key}/messages")), Some(Scope::Operator));
        assert_eq!(needs(&Method::DELETE, Some("/actors/{type}/{key}")), Some(Scope::Operator));
        assert_eq!(needs(&Method::GET, None), Some(Scope::Operator));
    }

    /// Only the flow routes take a worker token among what a host merges, whatever its own routes end with.
    #[test]
    fn a_merged_route_needs_operator_unless_it_is_a_flow_route() {
        for (method, template) in &FLOW_ROUTES {
            assert_eq!(needs_merged(method, Some(template)), Some(Scope::Worker), "{method} {template}");
            assert_eq!(needs_merged(method, Some(&format!("/api{template}"))), Some(Scope::Worker));
        }
        assert_eq!(needs_merged(&Method::DELETE, Some("/flows/{type}/{key}")), Some(Scope::Operator));
        for (method, template) in WORKER_ROUTES.iter().chain(&OPEN_ROUTES) {
            assert_eq!(needs_merged(method, Some(&format!("/tenants{template}"))), Some(Scope::Operator));
        }
        assert_eq!(needs_merged(&Method::GET, None), Some(Scope::Operator));
    }

    /// A host prefix joined with a shorter template of the API can read as a worker or open template, but never with
    /// its method: no route of the API whose template is a proper suffix of one of theirs has that method.
    #[test]
    fn a_prefix_joined_with_a_shorter_template_never_has_a_worker_route_s_method() {
        let document = cicada_axum::openapi_document();
        let paths = document["paths"].as_object().unwrap();
        for (method, template) in WORKER_ROUTES.iter().chain(&OPEN_ROUTES) {
            for (other, item) in paths.iter().filter(|(p, _)| p.as_str() != *template && template.ends_with(p.as_str()))
            {
                let key = method.as_str().to_lowercase();
                assert!(item.get(&key).is_none(), "a prefix + {method} {other} reads as {method} {template}");
            }
        }
    }

    /// Every worker route exists with its method in the OpenAPI document, and no other template of the API ends with a
    /// worker template, so the suffix match under a prefix cannot take another route for a worker route.
    #[test]
    fn the_worker_routes_exist_and_no_other_template_ends_with_one() {
        let document = cicada_axum::openapi_document();
        let paths = document["paths"].as_object().unwrap();
        for (method, template) in &WORKER_ROUTES {
            let item = paths.get(*template).unwrap_or_else(|| panic!("{template} is no route"));
            let key = method.as_str().to_lowercase();
            assert!(item.get(&key).is_some(), "{method} {template} is no route");
        }
        for (method, template) in WORKER_ROUTES.iter().chain(&OPEN_ROUTES) {
            assert!(paths.contains_key(*template), "{method} {template}");
            for other in paths.keys().filter(|p| p.as_str() != *template) {
                assert!(!other.ends_with(template), "{other} ends with the worker or open route {template}");
            }
        }
    }
}
