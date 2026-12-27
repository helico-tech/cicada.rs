//! Scoped bearer tokens for `serve` (ADR 0087, ADR 0090, ADR 0126): the lines of `App::tokens`, parsed once at the
//! start, and the check that wraps the API. A line is `<scopes> sha256:<64 hex digits> [name] [hosts=…] [calls=…]`; a
//! presented token is hashed with SHA-256 and compared with every stored hash in constant time. A `read` token reaches
//! the routes that read, a `worker` token those a worker needs, an `operator` token every route, and `GET /health`
//! needs none: each route states its scopes next to its description, and the check reads them from the OpenAPI document
//! of the routes ([`RouteScopes`]). A route is matched by its method and its route template, also under a prefix a host
//! nests the API under; a request that matches no route needs `operator`. A `worker` token with `hosts=` or `calls=`
//! reaches only what concerns these types ([`TypeLimit`], ADR 0146). The same layer logs each write that only an
//! operator may do.

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::extract::{MatchedPath, OriginalUri, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use cicada::api::{CallerAuth, CallerView, Problem, problem_types};
use cicada_axum::support::TypeLimit;
use cicada_axum::{ApiRoutes, RouteScopes, Scope};
use sha2::{Digest, Sha256};
use subtle::{ConditionallySelectable, ConstantTimeEq};

use crate::AppError;

/// The shortest token the check hashes: shorter ones are refused unhashed, so a weak token never works.
const MIN_TOKEN_CHARS: usize = 32;

/// The longest name of a token.
const MAX_NAME_CHARS: usize = 64;

/// What the log says in place of a name: a token cannot have one of these, in any case of the letters.
const NO_NAMES: [&str; 4] = ["unknown", "unnamed", "none", "host"];

/// The longest text of a request that a line of the log holds.
const MAX_LOGGED_BYTES: usize = 1024;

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

/// One line of `App::tokens`.
struct Token {
    digest: [u8; 32],
    scopes: Vec<Scope>,
    name: Option<String>,
    limit: Option<Arc<TypeLimit>>,
}

/// The lines of `App::tokens`: at least one, each with another hash.
pub(crate) struct Tokens(Vec<Token>);

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Tokens").field(&self.counts()).finish()
    }
}

impl Tokens {
    /// Parses lines of tokens. An error names a line by its number, never quoting it; lines that hold no token are an
    /// error too.
    fn parse(text: &str) -> Result<Self, String> {
        let mut tokens: Vec<(Token, usize)> = Vec::new();
        for (at, line) in text.lines().enumerate() {
            let number = at + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [scopes, hash, rest @ ..] = &fields[..] else {
                return Err(format!("line {number}: expected `<scopes> sha256:<64 hex digits> [name]`"));
            };
            // A name has no `=`, and each word of a limit has one.
            let (name, words) = match rest {
                [name, words @ ..] if !name.contains('=') => (Some(*name), words),
                words => (None, words),
            };
            let scope = |name: &str| Scope::ALL.into_iter().find(|scope| scope.name() == name);
            let scopes = scopes.split(',').map(scope).collect::<Option<Vec<_>>>().ok_or_else(|| {
                format!("line {number}: the scopes are not of read, worker and operator, with commas and no spaces")
            })?;
            let digest = hash.strip_prefix("sha256:").and_then(hex_digest).ok_or_else(|| {
                format!(
                    "line {number}: the hash is not `sha256:` and 64 hex digits (put the token's hash, not the token)"
                )
            })?;
            if !name.is_none_or(is_name) {
                return Err(format!(
                    "line {number}: the name is not 1 to {MAX_NAME_CHARS} letters, digits, `.`, `_`, `-` and `@`"
                ));
            }
            if name.is_some_and(|name| NO_NAMES.iter().any(|taken| taken.eq_ignore_ascii_case(name))) {
                let taken = NO_NAMES.join(", ");
                return Err(format!("line {number}: the log uses the names {taken} itself; take another one"));
            }
            if let Some((_, first)) = tokens.iter().find(|(token, _)| token.digest == digest) {
                return Err(format!("line {number}: the hash of line {first} again"));
            }
            let limit = TypeLimit::parse(name, words).map_err(|why| format!("line {number}: {why}"))?.map(Arc::new);
            if limit.is_some() && scopes.iter().any(|scope| *scope != Scope::Worker) {
                return Err(format!("line {number}: `hosts=` and `calls=` go with the scope `worker` alone"));
            }
            tokens.push((Token { digest, scopes, name: name.map(str::to_owned), limit }, number));
        }
        if tokens.is_empty() {
            return Err("it lists no tokens".to_owned());
        }
        Ok(Self(tokens.into_iter().map(|(token, _)| token).collect()))
    }

    /// How many tokens have each scope, as text; one with two scopes counts for both.
    fn counts(&self) -> String {
        let count = |scope: Scope| self.0.iter().filter(|token| token.scopes.contains(&scope)).count();
        Scope::ALL.map(|scope| format!("{} {}", count(scope), scope.name())).join(", ")
    }

    /// How many of the `worker` tokens are limited to types; empty without a `worker` token. A limit that was lost on
    /// its way here, as by a shell, shows in the log.
    fn limited(&self) -> String {
        let workers = self.0.iter().filter(|token| token.scopes.contains(&Scope::Worker)).count();
        let limited = self.0.iter().filter(|token| token.limit.is_some()).count();
        if workers == 0 { String::new() } else { format!("; {limited} of {workers} worker tokens limited to types") }
    }

    /// The entry of `token`: its SHA-256 compared with every stored hash in constant time, without stopping at a match.
    fn find(&self, token: &str) -> Option<&Token> {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let mut found = u64::MAX;
        for (at, stored) in (0..).zip(&self.0) {
            found.conditional_assign(&at, digest.ct_eq(&stored.digest));
        }
        self.0.get(usize::try_from(found).ok()?)
    }
}

/// Whether `text` can name a token: it goes into a line of the log as it is.
fn is_name(text: &str) -> bool {
    let known = |c: char| c.is_ascii_alphanumeric() || "._-@".contains(c);
    (1..=MAX_NAME_CHARS).contains(&text.len()) && text.chars().all(known)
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
            tracing::info!("API token check on: {} tokens{}", tokens.counts(), tokens.limited());
        }
        Auth::Host => tracing::info!("API token check off: the host authenticates"),
        Auth::Off => tracing::warn!(
            "API token check off (--no-auth): every program that reaches {listen} can use the API; only requests of web \
             pages are refused"
        ),
    }
}

/// What [`check`] knows of the routes it wraps.
struct Guard {
    scopes: RouteScopes,
    callers: Callers,
}

/// Who may call.
#[derive(Clone)]
pub(crate) enum Callers {
    /// Who has one of these tokens with a scope of the route.
    Known(Arc<Tokens>),
    /// Everyone: the node runs without auth.
    Open,
    /// Whom the host lets in.
    Host,
}

/// `routes`, the API's or those of one `App::routes`, behind the check by the scopes that they state. Each part has its
/// own table: a template is matched by its end, and one table for all would let a host's `/tenants/health` pass as the
/// open `/health` of the API. A route without a description needs `operator`.
pub(crate) fn guard(routes: ApiRoutes, callers: &Callers) -> Router {
    let guard = Guard { scopes: routes.scopes(), callers: callers.clone() };
    Router::from(routes).layer(middleware::from_fn_with_state(Arc::new(guard), check))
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

/// The check: `401` without a known token, `403` for a known token whose scopes lack the route or whose limit does. A
/// request that writes and that only `operator` reaches gives one line in the log ([`Audited`]). It tells the route who
/// calls, in the extensions of the request: `GET /node` answers it.
async fn check(State(guard): State<Arc<Guard>>, mut request: Request, next: Next) -> Response {
    let matched = request.extensions().get::<MatchedPath>().map(MatchedPath::as_str);
    let Some(needed) = guard.scopes.needed(request.method(), matched) else { return next.run(request).await };
    let (caller, refusal) = match &guard.callers {
        Callers::Host => ("host", None),
        Callers::Open => {
            let scopes = vec![Scope::Operator];
            request.extensions_mut().insert(CallerView { auth: CallerAuth::Open, scopes, name: None });
            ("none", None)
        }
        Callers::Known(tokens) => {
            match bearer_token(&request).and_then(|token| tokens.find(token).ok_or("Unknown bearer token")) {
                Err(why) => ("unknown", Some(unauthorized(&request, why))),
                Ok(token) => {
                    let reaches = needed.iter().any(|scope| token.scopes.contains(scope));
                    let refusal = if reaches {
                        token.limit.as_ref().and_then(|limit| beyond(&request, &guard.scopes, limit))
                    } else {
                        Some(forbidden(&request, &needed))
                    };
                    // The handlers check what a body names.
                    if let Some(limit) = &token.limit {
                        request.extensions_mut().insert(Arc::clone(limit));
                    }
                    let (scopes, name) = (token.scopes.clone(), token.name.clone());
                    request.extensions_mut().insert(CallerView { auth: CallerAuth::Tokens, scopes, name });
                    (token.name.as_deref().unwrap_or("unnamed"), refusal)
                }
            }
        }
    };
    let writes = !matches!(*request.method(), Method::GET | Method::HEAD);
    let mut audited = (writes && needed == [Scope::Operator]).then(|| Audited {
        caller,
        method: for_log(request.method().as_str()),
        path: for_log(&path_of(&request)),
        status: None,
    });
    let response = match refusal {
        Some(refusal) => refusal,
        None => next.run(request).await,
    };
    if let Some(audited) = &mut audited {
        audited.status = Some(response.status());
    }
    response
}

/// The line in the log of a write that only `operator` reaches: who sent it, what it asked and the status of the
/// answer, never the body. It is written on drop, as a request ends without an answer when its client goes away, and
/// the write may take effect all the same.
struct Audited<'a> {
    caller: &'a str,
    method: String,
    path: String,
    status: Option<StatusCode>,
}

impl Drop for Audited<'_> {
    fn drop(&mut self) {
        let Self { caller, method, path, status } = self;
        let status = status.map_or_else(|| "unanswered".to_owned(), |status| status.as_u16().to_string());
        tracing::info!(target: "cicada::audit", token = %caller, %method, %path, %status);
    }
}

/// `text` of a request as a line of the log can hold it: hyper lets bytes through that some readers take as the end of
/// a line or as a space, so whoever sends them could write a field or a line of their own. All but printable ASCII is
/// percent-encoded, and a long text ends with `<cut>`; no other `<` is left in it.
pub(crate) fn for_log(text: &str) -> String {
    let mut logged = String::new();
    for byte in text.bytes() {
        let whole = logged.len();
        if byte.is_ascii_graphic() && !b"\"<".contains(&byte) {
            logged.push(byte.into());
        } else {
            write!(logged, "%{byte:02X}").expect("a String takes everything");
        }
        if logged.len() > MAX_LOGGED_BYTES {
            logged.truncate(whole);
            logged.push_str("<cut>");
            break;
        }
    }
    logged
}

/// The path that the client asked for, also when the host nests the API under a prefix.
fn path_of(request: &Request) -> String {
    let uri: &Uri = request.extensions().get::<OriginalUri>().map_or(request.uri(), |original| &original.0);
    uri.path().to_owned()
}

fn unauthorized(request: &Request, why: &str) -> Response {
    let path = path_of(request);
    tracing::debug!("API token check: {} {} refused: {why}", for_log(request.method().as_str()), for_log(&path));
    let mut response = problem(StatusCode::UNAUTHORIZED, problem_types::UNAUTHORIZED, "Unauthorized", why, path);
    response.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer realm=\"cicada\""));
    response
}

fn forbidden(request: &Request, needed: &[Scope]) -> Response {
    let path = path_of(request);
    let why = format!("needs the {} scope", needed.iter().map(|scope| scope.name()).collect::<Vec<_>>().join(" or "));
    tracing::debug!("API token check: {} {} {why}", for_log(request.method().as_str()), for_log(&path));
    problem(StatusCode::FORBIDDEN, problem_types::FORBIDDEN, "Forbidden", &why, path)
}

/// The refusal of a request that `limit` keeps from its route.
fn beyond(request: &Request, scopes: &RouteScopes, limit: &TypeLimit) -> Option<Response> {
    let matched = request.extensions().get::<MatchedPath>().map(MatchedPath::as_str);
    let refusal = limit.check(scopes, request.method(), matched, request.uri()).err()?;
    let path = path_of(request);
    let (method, why) = (for_log(request.method().as_str()), &refusal.detail);
    tracing::debug!("API token check: {method} {} refused: {why}", for_log(&path));
    Some(refusal.render(&path))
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

    /// The scopes and the name of the entry of `token`.
    fn entry<'a>(tokens: &'a Tokens, token: &str) -> Option<(&'a [Scope], Option<&'a str>)> {
        tokens.find(token).map(|found| (&found.scopes[..], found.name.as_deref()))
    }

    #[test]
    fn good_lines_with_comments_and_upper_case_hex() {
        let text = format!("# the VM workers\nworker {WORKER_HASH}\n\n  # ops\noperator   {OPERATOR_HASH}  \n");
        let tokens = parse(&text).unwrap();
        assert_eq!(tokens.counts(), "0 read, 1 worker, 1 operator");
        assert_eq!(entry(&tokens, "test"), Some((&[Scope::Worker][..], None)), "upper-case hex of sha256(\"test\")");
        assert_eq!(entry(&tokens, "test2"), Some((&[Scope::Operator][..], None)));
        assert_eq!(entry(&tokens, "other"), None);
    }

    /// Two lines may have one name: that is how a token is replaced.
    #[test]
    fn a_line_has_one_or_more_scopes_and_may_have_a_name() {
        let longest = "n".repeat(MAX_NAME_CHARS);
        let text = format!(
            "read,worker {WORKER_HASH} shop-backend\nread {OPERATOR_HASH} shop-backend\noperator {} {longest}\n\
             operator {} jan.b_1@example.com",
            hash_of("3"),
            hash_of("4"),
        );
        let tokens = parse(&text).unwrap();
        assert_eq!(tokens.counts(), "2 read, 1 worker, 2 operator");
        assert_eq!(entry(&tokens, "test"), Some((&[Scope::Read, Scope::Worker][..], Some("shop-backend"))));
        assert_eq!(entry(&tokens, "test2"), Some((&[Scope::Read][..], Some("shop-backend"))));
        assert_eq!(entry(&tokens, "3"), Some((&[Scope::Operator][..], Some(longest.as_str()))));
        assert_eq!(entry(&tokens, "4"), Some((&[Scope::Operator][..], Some("jan.b_1@example.com"))));
    }

    /// The name is optional, and the words come in any order and as often as needed.
    #[test]
    fn a_worker_line_may_limit_its_token_to_types() {
        let text = format!(
            "worker {WORKER_HASH}  shop   hosts=shop.*  calls=cicada.agent-run hosts=crm\nworker {OPERATOR_HASH} calls=a\n\
             worker {} runner",
            hash_of("3"),
        );
        let tokens = parse(&text).unwrap();
        let limit = |token: &str| tokens.find(token).unwrap().limit.as_deref().cloned();
        let words = ["hosts=shop.*", "calls=cicada.agent-run", "hosts=crm"];
        assert_eq!(limit("test"), TypeLimit::parse(Some("shop"), &words).unwrap());
        assert_eq!(entry(&tokens, "test"), Some((&[Scope::Worker][..], Some("shop"))));
        assert_eq!(limit("test2"), TypeLimit::parse(None, &["calls=a"]).unwrap());
        assert_eq!(limit("3"), None, "no words, no limit");
        assert_eq!(tokens.limited(), "; 2 of 3 worker tokens limited to types");
        assert_eq!(parse(&format!("read {WORKER_HASH}")).unwrap().limited(), "");
    }

    #[test]
    fn each_refusal_names_its_line_and_never_its_text() {
        let plain = "a".repeat(64);
        let cases = [
            (format!("worker {plain}"), "line 1:"),
            (format!("# c\nworker sha256:{}", "g".repeat(64)), "line 2:"),
            (format!("worker {}", &WORKER_HASH[..70]), "line 1:"),
            (format!("admin {WORKER_HASH}"), "line 1:"),
            (format!("worker {WORKER_HASH} extra field"), "line 1:"),
            (format!("worker {WORKER_HASH} shop what"), "line 1: after the name come only"),
            (format!("worker {WORKER_HASH} hosts=shop what"), "line 1: after the name come only"),
            (format!("worker {WORKER_HASH} what=shop"), "line 1: after the name come only"),
            (format!("worker {WORKER_HASH} shop calls=what.*"), "line 1: `calls=` takes"),
            (format!("worker {WORKER_HASH} shop hosts=*"), "line 1: `hosts=` takes"),
            (format!("read,worker {WORKER_HASH} shop hosts=what"), "line 1: `hosts=` and `calls=` go with"),
            (format!("read {WORKER_HASH} calls=what"), "line 1: `hosts=` and `calls=` go with"),
            (format!("operator {WORKER_HASH} shop calls=what"), "line 1: `hosts=` and `calls=` go with"),
            (format!("worker {WORKER_HASH} what:name"), "line 1: the name"),
            (format!("worker {WORKER_HASH} {}", "n".repeat(MAX_NAME_CHARS + 1)), "line 1: the name"),
            (format!("worker {WORKER_HASH} unknown"), "line 1: the log uses the names"),
            (format!("worker {WORKER_HASH} Unknown"), "line 1: the log uses the names"),
            (format!("worker {WORKER_HASH} unnamed"), "line 1: the log uses the names"),
            (format!("worker {WORKER_HASH} none"), "line 1: the log uses the names"),
            (format!("worker {WORKER_HASH} host"), "line 1: the log uses the names"),
            (format!("read, worker {WORKER_HASH}"), "line 1: the scopes"),
            (format!("read,admin {WORKER_HASH}"), "line 1: the scopes"),
            (format!("read,,worker {WORKER_HASH}"), "line 1: the scopes"),
            (format!("worker {WORKER_HASH}\noperator {}", WORKER_HASH.to_lowercase()), "line 2: the hash of line 1"),
            (plain.clone(), "line 1:"),
            ("# nothing\n\n".to_owned(), "no tokens"),
        ];
        for (text, expected) in cases {
            let error = parse(&text).unwrap_err();
            assert!(error.starts_with("App::tokens: ") && error.contains(expected), "{error} for {text:?}");
            assert!(
                !error.contains(&plain)
                    && !error.contains("admin")
                    && !error.contains("ggg")
                    && !error.contains("what"),
                "{error}"
            );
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
        assert_eq!(entry(&tokens, &token), Some((&[Scope::Operator][..], None)));
    }

    /// The scopes of the API, as `serve` gives them to its check.
    fn api_scopes() -> RouteScopes {
        ApiRoutes::new(Router::new(), cicada_axum::openapi_document()).scopes()
    }

    #[test]
    fn needs_matches_method_and_template_also_under_a_prefix() {
        let scopes = api_scopes();
        let needs = |method: &Method, matched: Option<&str>| scopes.needed(method, matched);
        let read = Some(vec![Scope::Read, Scope::Operator]);
        let worker = Some(vec![Scope::Worker, Scope::Operator]);
        assert_eq!(needs(&Method::GET, Some("/health")), None);
        assert_eq!(needs(&Method::GET, Some("/api/health")), None);
        assert_eq!(needs(&Method::HEAD, Some("/health")), None, "a HEAD probe");
        assert_eq!(needs(&Method::HEAD, Some("/actors")), read);
        assert_eq!(needs(&Method::POST, Some("/leases")), worker);
        assert_eq!(needs(&Method::POST, Some("/api/leases")), worker);
        assert_eq!(needs(&Method::GET, Some("/api/actors/{type}/{key}/mailbox")), read);
        // No route: the `405` of a path that only takes a `POST`, found by the end of `/messages`.
        assert_eq!(needs(&Method::GET, Some("/api/actors/{type}/{key}/messages")), read);
        assert_eq!(needs(&Method::DELETE, Some("/actors/{type}/{key}")), Some(vec![Scope::Operator]));
        assert_eq!(needs(&Method::GET, None), Some(vec![Scope::Operator]));
    }

    #[test]
    fn a_text_of_a_request_is_logged_in_ascii_and_cut() {
        assert_eq!(for_log("/actors/a%20b/{x}?"), "/actors/a%20b/{x}?");
        assert_eq!(for_log("/a\u{85}b\u{2028}\u{9b}\u{a0}\"<\x7f c"), "/a%C2%85b%E2%80%A8%C2%9B%C2%A0%22%3C%7F%20c");
        let longest = "a".repeat(MAX_LOGGED_BYTES);
        assert_eq!(for_log(&longest), longest);
        assert_eq!(for_log(&format!("{longest}b")), format!("{longest}<cut>"));
        let split = format!("{}\u{85}", &longest[2..]);
        assert_eq!(for_log(&split), format!("{}<cut>", &longest[2..]), "no half of a percent-encoded byte");
    }

    /// A router without a document, as a host merges its own: `operator`, whatever its routes end with.
    #[test]
    fn a_route_without_a_description_needs_operator() {
        let scopes = ApiRoutes::from(Router::new()).scopes();
        for (method, template) in [
            (Method::GET, "/health"),
            (Method::HEAD, "/tenants/health"),
            (Method::GET, "/tenants/types"),
            (Method::POST, "/tenants/leases"),
            (Method::PUT, "/flows/{type}/{key}"),
        ] {
            assert_eq!(scopes.needed(&method, Some(template)), Some(vec![Scope::Operator]), "{method} {template}");
        }
        assert_eq!(scopes.needed(&Method::GET, None), Some(vec![Scope::Operator]));
    }
}
