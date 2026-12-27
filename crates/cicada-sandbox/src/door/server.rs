//! The door's server: the run token, a place, the body with the checks of [`super::rules`], the budget, and the
//! exchange with the upstream in a task of its own, which relays the answer to the client and counts it to its end,
//! whatever the client does.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER, USER_AGENT};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use http_body_util::{BodyExt, LengthLimitError, Limited};
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};

use super::count::{Counters, End, Flight, Ledger, Progress, Sse, start_tokens};
use super::proxy::{self, Seam};
use super::rules::{self, Refused, refused};
use super::tools::{self, Remote};
use super::usage::{BUDGET_PLACES, DoorUsage, Rates, USAGE_FILE, decimal};
use super::{DOOR_FILE, DoorFile, KeyKind, MAX_BODY, MCP_PLACES, OAUTH_BETA, PLACES, TUNNELS, upstream_base};

/// The endpoints the door serves, both with `POST`.
const ENDPOINTS: [&str; 2] = ["/v1/messages", "/v1/messages/count_tokens"];

/// The endpoint whose answers are counted and kept to the budget.
const MESSAGES: &str = ENDPOINTS[0];

/// The methods the log line shows as they are.
const METHODS: [&str; 9] = ["GET", "POST", "PUT", "DELETE", "HEAD", "OPTIONS", "PATCH", "TRACE", "CONNECT"];

/// The request headers sent on as they came; `content-type` is `application/json`, as the door encodes the body
/// itself, `anthropic-beta` is sent as one header of the betas checked, and the real key is `x-api-key`, or
/// `Authorization: Bearer` for a subscription's token.
const REQUEST_HEADERS: [HeaderName; 4] =
    [ACCEPT, HeaderName::from_static("anthropic-version"), USER_AGENT, HeaderName::from_static("x-app")];

/// The most characters of a method, a path or a model the log line shows of one the client chose freely, escaped.
const LOGGED_CHARS: usize = 64;

/// The answer's headers sent back: the SDK reads a body by its `content-type`, and Claude Code's retries read the
/// last two. Hop-by-hop headers and `content-length` stay behind, as the door frames the body itself.
const RESPONSE_HEADERS: [HeaderName; 4] =
    [CONTENT_TYPE, HeaderName::from_static("request-id"), RETRY_AFTER, HeaderName::from_static("x-should-retry")];

/// How long the door waits to reach the upstream, and its proxy to resolve a name and to connect to one of its
/// addresses; an answer or a tunnel has no limit, as the run's time limit ends it.
pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The TCP keep-alive of the connections to the upstream.
const KEEP_ALIVE: Duration = Duration::from_secs(30);

/// How long the door waits for the exchanges under way and the tunnels open after its shutdown starts.
const GRACE: Duration = Duration::from_secs(5);

/// The pieces of an answer the relay holds before the exchange waits for its client.
const RELAY_PIECES: usize = 16;

/// The name of the temporary file `usage.json` is written to before its rename.
const USAGE_TEMPORARY: &str = ".usage.json.tmp";

/// A door ready to serve: its config, the real key, the upstream's base and the client that reaches it, the prices
/// and the budget in exact units, the remote MCP servers with their credentials, and how its proxy resolves a name and
/// connects to an address.
#[derive(Clone)]
pub struct Door {
    inner: Arc<Inner>,
    seam: Seam,
    /// How long the MCP servers have to list their tools, and a tool call to end.
    mcp_times: (Duration, Duration),
}

struct Inner {
    file: DoorFile,
    /// The LLM upstream and its key; none for a door without the LLM part.
    upstream: Option<Upstream>,
    client: reqwest::Client,
    rates: BTreeMap<String, Rates>,
    /// The budget in nano-dollars.
    budget: u64,
    /// The requests that wait for a place.
    waiting: AtomicUsize,
    /// The remote MCP servers, in the config's order.
    remotes: Vec<Remote>,
    /// The tool calls that wait for a place.
    mcp_waiting: AtomicUsize,
}

/// The LLM upstream of a door with the LLM part: its URL without a trailing `/`, to which the request's path is
/// appended, the header that carries the real key with its value, and whether the key is a subscription's token.
struct Upstream {
    base: String,
    key: (HeaderName, HeaderValue),
    oauth: bool,
}

impl fmt::Debug for Door {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Neither the token nor the key.
        let upstream = self.inner.upstream.as_ref().map(|upstream| &upstream.base);
        formatter.debug_struct("Door").field("upstream", &upstream).finish_non_exhaustive()
    }
}

impl Door {
    /// Reads `<input>/door.json`, its key file when it has the LLM part, and the credential file of each MCP server,
    /// and checks them: `Err` with why, for bad input. The upstream is `https`, or `http` to a loopback address, with
    /// no user, query or fragment; the key and each credential, their trailing whitespace trimmed, are not empty and
    /// fit a header. A door without the LLM part reads no key.
    pub fn open(input: &Path) -> Result<Door, String> {
        let path = input.join(DOOR_FILE);
        let text =
            std::fs::read_to_string(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let file = DoorFile::parse(&text)?;
        let upstream = match (&file.upstream, file.key_path(input)) {
            (Some(upstream), Some(key_path)) => {
                let kind = file.kind_of_key();
                let key = read_key(&key_path, kind)?;
                Some(Upstream { base: upstream_base(upstream)?, key, oauth: kind == KeyKind::OauthToken })
            }
            _ => None,
        };
        let rates = file
            .prices
            .iter()
            .flatten()
            .map(|(model, price)| Rates::of(price).map(|rates| (model.clone(), rates)))
            .collect::<Result<_, _>>()
            .map_err(|why| format!("door.json has a price that {why}"))?;
        // A door without the LLM part has no budget: it counts no request, as it sends none.
        let budget = match file.budget {
            Some(budget) => decimal(budget, BUDGET_PLACES).map_err(|why| format!("door.json's budget {why}"))?,
            None => 0,
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            // No proxy from the environment: the key goes to the upstream's host only.
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT)
            .tcp_keepalive(KEEP_ALIVE)
            .build()
            .map_err(|error| format!("cannot build the upstream's client: {error}"))?;
        let remotes = file.mcp.iter().map(|server| Remote::open(server, input)).collect::<Result<_, _>>()?;
        let (waiting, mcp_waiting) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let inner = Arc::new(Inner { file, upstream, client, rates, budget, waiting, remotes, mcp_waiting });
        Ok(Door { inner, seam: Seam::system(), mcp_times: (tools::LIST_TIME, tools::CALL_TIME) })
    }

    /// The same door, whose proxy resolves a name with `resolve` and connects to an address with `connect` instead of
    /// the system's resolver and TCP. For tests, which resolve a name to an address of their choice and connect it to
    /// a local server; not part of the door's API.
    #[doc(hidden)]
    pub fn with_seam<R, RF, C, CF>(mut self, resolve: R, connect: C) -> Door
    where
        R: Fn(String, u16) -> RF + Send + Sync + 'static,
        RF: Future<Output = io::Result<Vec<std::net::IpAddr>>> + Send + 'static,
        C: Fn(std::net::SocketAddr) -> CF + Send + Sync + 'static,
        CF: Future<Output = io::Result<tokio::net::TcpStream>> + Send + 'static,
    {
        self.seam = Seam::new(resolve, connect);
        self
    }

    /// The same door, whose MCP endpoint gives the servers `list` to list their tools and a call `call` to end, instead
    /// of 30 and 120 seconds. For tests, which wait for these limits in real time, as a paused clock also jumps to the
    /// time-outs of the connections the test opens; not part of the door's API.
    #[doc(hidden)]
    pub fn with_mcp_times(mut self, list: Duration, call: Duration) -> Door {
        self.mcp_times = (list, call);
        self
    }

    /// How long the MCP servers have to list their tools, and a tool call to end.
    pub(super) fn mcp_times(&self) -> (Duration, Duration) {
        self.mcp_times
    }

    /// How the proxy resolves and connects.
    pub(super) fn seam(&self) -> &Seam {
        &self.seam
    }

    /// The door's config.
    pub fn file(&self) -> &DoorFile {
        &self.inner.file
    }

    /// How many requests wait for a place now, as all [`PLACES`](super::PLACES) are taken. For tests, which wait for
    /// a request to wait before they act; not part of the door's API.
    #[doc(hidden)]
    pub fn waiting(&self) -> usize {
        self.inner.waiting.load(Ordering::SeqCst)
    }

    /// How many tool calls of the MCP endpoint wait for a place now, as all [`MCP_PLACES`](super::MCP_PLACES) are
    /// taken. For tests, which wait for a call to wait before they act; not part of the door's API.
    #[doc(hidden)]
    pub fn mcp_waiting(&self) -> usize {
        self.inner.mcp_waiting.load(Ordering::SeqCst)
    }

    /// The count of the tool calls that wait for a place.
    pub(super) fn mcp_waiting_count(&self) -> &AtomicUsize {
        &self.inner.mcp_waiting
    }

    /// The remote MCP servers, in the config's order.
    pub(super) fn remotes(&self) -> &[Remote] {
        &self.inner.remotes
    }

    /// The client of the upstream and the MCP servers: no redirect followed, no proxy from the environment.
    pub(super) fn client(&self) -> &reqwest::Client {
        &self.inner.client
    }

    /// Whether `headers` carry the run token, as `x-api-key` or `Authorization: Bearer`, on every credential header
    /// they have; compared in constant time.
    fn authorised(&self, headers: &HeaderMap) -> bool {
        let token = self.inner.file.token.as_bytes();
        let mut seen = false;
        for value in headers.get_all("x-api-key") {
            seen = true;
            if !bool::from(value.as_bytes().ct_eq(token)) {
                return false;
            }
        }
        for value in headers.get_all(AUTHORIZATION) {
            seen = true;
            let Some(bearer) = value.as_bytes().strip_prefix(b"Bearer ") else { return false };
            if !bool::from(bearer.ct_eq(token)) {
                return false;
            }
        }
        seen
    }
}

/// The real key in `key_path`, its trailing whitespace trimmed, with the header that carries it for `kind`:
/// `x-api-key`, or `Authorization: Bearer` for a subscription's token. `Err` with why, when it cannot be read, is empty
/// or does not fit a header.
fn read_key(key_path: &Path, kind: KeyKind) -> Result<(HeaderName, HeaderValue), String> {
    let key = std::fs::read_to_string(key_path)
        .map_err(|error| format!("cannot read the key file {}: {error}", key_path.display()))?;
    let key = key.trim_end();
    if key.is_empty() {
        return Err(format!("the key file {} is empty", key_path.display()));
    }
    let (name, value) = match kind {
        KeyKind::OauthToken => (AUTHORIZATION, format!("Bearer {key}")),
        KeyKind::ApiKey => (HeaderName::from_static("x-api-key"), key.to_owned()),
    };
    let mut value = HeaderValue::from_str(&value)
        .map_err(|_| format!("the key in {} does not fit a header", key_path.display()))?;
    value.set_sensitive(true);
    Ok((name, value))
}

/// Why [`serve`] ended without its usage written whole.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ServeError {
    /// The usage file cannot be written before the door is ready: bad input, which `cicada-sandbox door` exits 2 for.
    #[error("cannot write the usage file {}: {source}", path.display())]
    Output {
        /// The usage file.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
    /// The server failed; `cicada-sandbox door` exits 6.
    #[error("the door failed: {0}")]
    Server(io::Error),
    /// The usage file cannot be written at the end; `cicada-sandbox door` exits 1.
    #[error("cannot write the usage file {} at the end: {source}", path.display())]
    FinalWrite {
        /// The usage file.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
}

/// The door at work: its config, its places, its tunnels' and tool calls' places, its account, whether it stops, and
/// whether its tunnels are cut.
pub(super) struct Run {
    pub(super) door: Door,
    places: Arc<Semaphore>,
    pub(super) tunnels: Arc<Semaphore>,
    pub(super) mcp_places: Arc<Semaphore>,
    pub(super) stopping: watch::Receiver<bool>,
    /// True once the grace after the stop is over: the tunnels still open end.
    pub(super) cut: watch::Receiver<bool>,
    ledger: Mutex<Ledger>,
    /// The usage to write, sent to the one task that writes it.
    published: watch::Sender<DoorUsage>,
}

impl Run {
    fn ledger(&self) -> MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends the usage of `ledger`, the requests under way included, to the writer, when it changed.
    fn publish(&self, ledger: &Ledger) {
        let current = ledger.with_under_way();
        self.published.send_if_modified(|usage| {
            let changed = *usage != current;
            if changed {
                *usage = current;
            }
            changed
        });
    }

    /// Changes the ledger with `change`, and publishes its usage.
    pub(super) fn account<T>(&self, change: impl FnOnce(&mut Ledger) -> T) -> T {
        let mut ledger = self.ledger();
        let result = change(&mut ledger);
        self.publish(&ledger);
        result
    }
}

/// Serves `door` on `listener` until `shutdown` resolves, and keeps its usage in `<output>/usage.json`: written empty
/// before the first request is answered, after each message request that starts, counted answer, tunnel, tool call and
/// refusal, and at the end. Before it serves, a line on stderr names the address it listens on. `GET /ready` answers
/// 204 without a token. A `CONNECT` is the proxy's, for the hosts of [`DoorFile::egress`]; `/mcp` is the MCP endpoint
/// of the servers of [`DoorFile::mcp`].
///
/// At `shutdown` it stops accepting and closes its idle connections, so a new request finds the door closed; a request
/// or a tool call that waits for a place, and a request whose body ends after it, answers 503. It waits up to 5 seconds
/// for the exchanges, tool calls and tunnels under way, counts each exchange still under way as cut, each tool call
/// still under way as an error of its tool, and cuts each tunnel still open, writes the usage and answers it.
///
/// The exchanges counted as cut are not aborted when `serve` returns: their tasks run on in the runtime. In the
/// binary, the process's exit ends them; a host that runs `serve` in its own process ends them by ending its runtime.
pub async fn serve(
    door: Door,
    listener: TcpListener,
    output: PathBuf,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<DoorUsage, ServeError> {
    serve_all(door, vec![listener], output, shutdown).await
}

/// [`serve`] on every listener of `listeners` at once, as the binary does on each address its `--listen` name gives.
/// With no listener it accepts nothing, writes its usage and waits for `shutdown`; the binary never gives none, as it
/// exits 2 when its `--listen` gives no address.
pub async fn serve_all(
    door: Door,
    listeners: Vec<TcpListener>,
    output: PathBuf,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<DoorUsage, ServeError> {
    let mut ledger = Ledger::new(door.inner.rates.clone(), door.inner.budget);
    if !door.inner.file.egress.is_empty() {
        ledger.usage.egress_mut();
    }
    if !door.inner.file.mcp.is_empty() {
        ledger.usage.mcp_mut();
    }
    let usage = ledger.usage.clone();
    write_usage(&output, &usage)
        .await
        .map_err(|source| ServeError::Output { path: output.join(USAGE_FILE), source })?;
    // The addresses it got: `--listen` may ask for port 0.
    let addresses: Vec<String> =
        listeners.iter().filter_map(|listener| listener.local_addr().ok()).map(|address| address.to_string()).collect();
    if !addresses.is_empty() {
        eprintln!("cicada-sandbox door: listening on {}", addresses.join(", "));
    }
    let (published, changes) = watch::channel(usage);
    let (stop, stopping) = watch::channel(false);
    let (cut_tunnels, cut) = watch::channel(false);
    let places = Arc::new(Semaphore::new(PLACES));
    let tunnels = Arc::new(Semaphore::new(TUNNELS));
    let mcp_places = Arc::new(Semaphore::new(MCP_PLACES));
    let run = Arc::new(Run {
        door,
        places: places.clone(),
        tunnels: tunnels.clone(),
        mcp_places: mcp_places.clone(),
        stopping,
        cut,
        ledger: Mutex::new(ledger),
        published,
    });
    let (end_writes, writes_end) = oneshot::channel::<()>();
    let writer = tokio::spawn(write_changes(changes, writes_end, output.clone()));
    let router = Router::new().fallback(handle).with_state(run.clone());
    let (graceful, stopped) = oneshot::channel::<()>();
    let server = axum::serve(Listeners { listeners, next: 0 }, router).with_graceful_shutdown(async move {
        let _ = stopped.await;
    });
    let mut server = std::pin::pin!(server.into_future());
    let mut served = tokio::select! {
        served = &mut server => Some(served),
        () = shutdown => None,
    };
    let _ = stop.send(true);
    let _ = graceful.send(());
    if served.is_none() {
        let drained = async {
            let served = (&mut server).await;
            // Every place free: no exchange or tool call is under way, and no tunnel open.
            let _ = places.acquire_many(PLACES as u32).await;
            let _ = tunnels.acquire_many(TUNNELS as u32).await;
            let _ = mcp_places.acquire_many(MCP_PLACES as u32).await;
            served
        };
        served = tokio::time::timeout(GRACE, drained).await.ok();
    }
    let _ = cut_tunnels.send(true);
    let usage = {
        let mut ledger = run.ledger();
        for line in ledger.settle_all() {
            eprintln!("cicada-sandbox door: {line} at the stop");
        }
        for key in ledger.cut_calls() {
            eprintln!("cicada-sandbox door: POST /mcp tools/call {key} cut at the stop, counted as an error");
        }
        DoorUsage { complete: true, ..ledger.usage.clone() }
    };
    // The writer ends after the write under way, if one is: the last write is this one.
    let _ = end_writes.send(());
    let _ = writer.await;
    write_usage(&output, &usage)
        .await
        .map_err(|source| ServeError::FinalWrite { path: output.join(USAGE_FILE), source })?;
    match served {
        Some(Err(error)) => Err(ServeError::Server(error)),
        _ => Ok(usage),
    }
}

/// Several listeners as one: the next connection of any of them, each asked first in turn.
struct Listeners {
    listeners: Vec<TcpListener>,
    next: usize,
}

impl axum::serve::Listener for Listeners {
    type Io = tokio::net::TcpStream;
    type Addr = std::net::SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let accepted = std::future::poll_fn(|context| {
                let count = self.listeners.len();
                for offset in 0..count {
                    let index = (self.next + offset) % count;
                    if let Poll::Ready(accepted) = self.listeners[index].poll_accept(context) {
                        self.next = (index + 1) % count;
                        return Poll::Ready(accepted);
                    }
                }
                Poll::Pending
            })
            .await;
            match accepted {
                Ok(accepted) => return accepted,
                // As axum's own listener: a connection that failed is skipped; another error, as too many open files,
                // waits a second.
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::ConnectionRefused
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::ConnectionReset
                    ) => {}
                Err(error) => {
                    eprintln!("cicada-sandbox door: cannot accept a connection: {error}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listeners.first().ok_or_else(|| io::Error::other("no listener"))?.local_addr()
    }
}

/// The one writer of `usage.json` until `end`: writes each usage it is sent; a write that fails is logged, and the next
/// tries again.
async fn write_changes(mut changes: watch::Receiver<DoorUsage>, mut end: oneshot::Receiver<()>, output: PathBuf) {
    loop {
        tokio::select! {
            biased;
            _ = &mut end => return,
            changed = changes.changed() => if changed.is_err() { return },
        }
        let usage = changes.borrow_and_update().clone();
        if let Err(error) = write_usage(&output, &usage).await {
            eprintln!(
                "cicada-sandbox door: cannot write {}: {error}; the next write tries again",
                output.join(USAGE_FILE).display()
            );
        }
    }
}

/// Writes `usage` whole to `<output>/usage.json`, through a temporary file and a rename, off the async runtime.
async fn write_usage(output: &Path, usage: &DoorUsage) -> io::Result<()> {
    let (output, usage) = (output.to_path_buf(), usage.clone());
    tokio::task::spawn_blocking(move || write_usage_now(&output, &usage)).await.map_err(io::Error::other)?
}

/// Writes `usage` whole to `<output>/usage.json`, through a temporary file and a rename.
fn write_usage_now(output: &Path, usage: &DoorUsage) -> io::Result<()> {
    let temporary = output.join(USAGE_TEMPORARY);
    std::fs::write(&temporary, serde_json::to_vec_pretty(usage)?)?;
    std::fs::rename(&temporary, output.join(USAGE_FILE))
}

/// The answer to a request the door made itself: its status, error type, rule and message, and the request's model.
struct Refusal {
    status: StatusCode,
    kind: &'static str,
    refused: Refused,
    model: Option<String>,
}

impl Refusal {
    fn new(status: StatusCode, kind: &'static str, rule: &'static str, message: impl Into<String>) -> Self {
        Refusal { status, kind, refused: refused(rule, message), model: None }
    }

    /// A 403 for a rule of what passes.
    fn forbidden(refused: Refused, model: Option<String>) -> Self {
        let message = format!("the door refuses: {}", refused.message);
        Refusal {
            status: StatusCode::FORBIDDEN,
            kind: "permission_error",
            refused: Refused { message, ..refused },
            model,
        }
    }
}

/// One request: a `CONNECT`, the proxy's; one in absolute form, plain HTTP, refused (403); `/ready`; `/mcp`, the MCP
/// endpoint's; then the token (401), the endpoint (404), a place (503 once the door stops), the body, read only now
/// (413, 400), the rules (403) and the budget (403), and the upstream's answer, or 502. One line on stderr per request:
/// a refusal's at once, an exchange's at its end, with what it counted.
async fn handle(State(run): State<Arc<Run>>, request: Request) -> Response {
    if request.method() == Method::CONNECT {
        return proxy::connect(&run, request).await;
    }
    if request.uri().scheme().is_some() {
        return proxy::plain_http(&run, &request);
    }
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    if method == Method::GET && path == "/ready" {
        return StatusCode::NO_CONTENT.into_response();
    }
    if path == tools::PATH {
        return tools::handle(&run, request).await;
    }
    // A method or a path the client chose freely is escaped and cut, so it cannot write lines or bulk into the log.
    let line = format!(
        "{} {}",
        logged(method.as_str(), METHODS.contains(&method.as_str())),
        logged(&path, ENDPOINTS.contains(&path.as_str()))
    );
    match answer(&run, request, &line).await {
        Ok(response) => response,
        Err(refusal) => {
            run.account(|ledger| ledger.refuse(refusal.refused.rule));
            let model = match refusal.model {
                Some(model) => logged(&model, run.door.inner.file.has_model(&model)),
                None => "-".to_owned(),
            };
            eprintln!("cicada-sandbox door: {line} {model} {}", refusal.status.as_u16());
            error(refusal.status, refusal.kind, &refusal.refused.message)
        }
    }
}

/// `text` as it is when `known`, else escaped and cut to [`LOGGED_CHARS`] characters.
pub(super) fn logged(text: &str, known: bool) -> String {
    if known { text.to_owned() } else { format!("{:?}", text.chars().take(LOGGED_CHARS).collect::<String>()) }
}

/// The answer to a request other than `/ready`: the upstream's, relayed, or a refusal.
async fn answer(run: &Arc<Run>, request: Request, line: &str) -> Result<Response, Refusal> {
    let door = &run.door;
    if !door.authorised(request.headers()) {
        let message = "the run token is missing or wrong";
        return Err(Refusal::new(StatusCode::UNAUTHORIZED, "authentication_error", "token", message));
    }
    // A door without the LLM part serves none of its endpoints.
    let (endpoint, upstream) =
        match (ENDPOINTS.iter().find(|endpoint| **endpoint == request.uri().path()), &door.inner.upstream) {
            (Some(endpoint), Some(upstream)) if request.method() == Method::POST => (*endpoint, upstream),
            (_, Some(_)) => {
                let message =
                    format!("the door serves only POST {}, and MCP at {}", ENDPOINTS.join(" and POST "), tools::PATH);
                return Err(Refusal::new(StatusCode::NOT_FOUND, "not_found_error", "path", message));
            }
            (_, None) => {
                let message = format!("the door has no LLM, and serves only MCP at {}", tools::PATH);
                return Err(Refusal::new(StatusCode::NOT_FOUND, "not_found_error", "path", message));
            }
        };
    // The place comes first: a request that waits for one has none of its body in memory.
    let Some(place) = take_place(run).await else { return Err(stopping(None)) };
    let messages = endpoint == MESSAGES;
    let Checked { request, model, max_tokens, input_tokens } = read_request(door, upstream, endpoint, request).await?;
    // The body may have ended after the stop.
    if *run.stopping.borrow() {
        return Err(stopping(Some(model)));
    }
    let flight = Flight {
        model: model.clone(),
        endpoint,
        messages,
        max_tokens,
        input_tokens,
        line: format!("{line} {model}"),
        answered: None,
        status: None,
        stream: false,
        progress: Progress::default(),
        json: None,
    };
    let id = run.account(|ledger| if messages && ledger.budget_spent() { None } else { Some(ledger.start(flight)) });
    let Some(id) = id else {
        let refusal = refused("budget", "the run's budget is spent");
        return Err(Refusal::forbidden(refusal, Some(model)));
    };
    let (head, headed) = oneshot::channel();
    tokio::spawn(exchange(run.clone(), id, place, request, head));
    // The exchange goes on, and is counted, if this handler is dropped with its client.
    match headed.await {
        Ok(Some((status, headers, pieces))) => {
            let mut response = Response::builder().status(status);
            for name in &RESPONSE_HEADERS {
                for value in headers.get_all(name) {
                    response = response.header(name, value);
                }
            }
            Ok(response.body(Body::from_stream(Relay(pieces))).unwrap_or_else(|why| {
                error(StatusCode::BAD_GATEWAY, "api_error", &format!("the upstream's answer cannot be passed: {why}"))
            }))
        }
        _ => Ok(error(StatusCode::BAD_GATEWAY, "api_error", "the door cannot reach the LLM upstream")),
    }
}

/// The 503 of a request that finds the door stopping, naming `model` once its body is read.
fn stopping(model: Option<String>) -> Refusal {
    let refusal = Refusal::new(StatusCode::SERVICE_UNAVAILABLE, "api_error", "stopping", "the door is stopping");
    Refusal { model, ..refusal }
}

/// A request that passed the rules: the one to send, its model, its `max_tokens` (0 for token counting), and the input
/// tokens it starts at.
struct Checked {
    request: reqwest::RequestBuilder,
    model: String,
    max_tokens: u64,
    input_tokens: u64,
}

/// Reads the body of a request to `endpoint` and checks it: the request to the upstream, or a refusal. Of the body,
/// only the encoded one of the request to send outlives the call.
async fn read_request(door: &Door, upstream: &Upstream, endpoint: &str, request: Request) -> Result<Checked, Refusal> {
    let query = request.uri().query().map(str::to_owned);
    let (parts, body) = request.into_parts();
    let bytes = match Limited::new(body, MAX_BODY).collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(why) if why.downcast_ref::<LengthLimitError>().is_some() => {
            let message = format!("the body is over {MAX_BODY} bytes");
            return Err(Refusal::new(StatusCode::PAYLOAD_TOO_LARGE, "request_too_large", "body", message));
        }
        Err(why) => {
            let message = format!("the body cannot be read: {why}");
            return Err(Refusal::new(StatusCode::BAD_REQUEST, "invalid_request_error", "body", message));
        }
    };
    let body: Map<String, Value> = match serde_json::from_slice(&bytes) {
        Ok(body) => body,
        Err(why) => {
            let message = format!("the body is not a JSON object: {why}");
            return Err(Refusal::new(StatusCode::BAD_REQUEST, "invalid_request_error", "body", message));
        }
    };
    let model = body.get("model").and_then(Value::as_str).map(str::to_owned);
    let messages = endpoint == MESSAGES;
    let checked = rules::check_query(query.as_deref())
        .and_then(|()| rules::check_headers(&parts.headers, &door.inner.file))
        .and_then(|betas| rules::check_body(&body, &door.inner.file).map(|()| betas))
        .and_then(|betas| (if messages { rules::check_max_tokens(&body) } else { Ok(0) }).map(|max| (betas, max)));
    let (betas, max_tokens) = checked.map_err(|refused| Refusal::forbidden(refused, model.clone()))?;
    // The body as checked, encoded again: a key that occurred twice is sent once, with the value checked. A map of
    // JSON values always encodes.
    let encoded = serde_json::to_vec(&body).unwrap_or_default();
    let input_tokens = start_tokens(encoded.len(), &body);
    let request = upstream_request(door, upstream, endpoint, query.as_deref(), &parts.headers, &betas, encoded);
    // Every rule passed, so the model has a price.
    Ok(Checked { request, model: model.unwrap_or_default(), max_tokens, input_tokens })
}

/// A place for a request, once one is free; none once the door stops, also while it waits.
async fn take_place(run: &Run) -> Option<OwnedSemaphorePermit> {
    take_place_in(run, &run.places, &run.door.inner.waiting).await
}

/// A place of `places`, once one is free, counted in `waiting` while it waits; none once the door stops, also while it
/// waits.
pub(super) async fn take_place_in(
    run: &Run,
    places: &Arc<Semaphore>,
    waiting: &AtomicUsize,
) -> Option<OwnedSemaphorePermit> {
    if let Ok(place) = places.clone().try_acquire_owned() {
        return (!*run.stopping.borrow()).then_some(place);
    }
    let _waits = Waiting::new(waiting);
    let mut stopping = run.stopping.clone();
    let place = tokio::select! {
        biased;
        _ = stopping.wait_for(|stopping| *stopping) => return None,
        place = places.clone().acquire_owned() => place.ok()?,
    };
    (!*run.stopping.borrow()).then_some(place)
}

/// One request counted in [`Door::waiting`] while it lives, also when its handler is dropped with its client.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Waiting(count)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The checked request to the upstream, with the real key, and with a subscription's token [`OAUTH_BETA`] among the
/// betas, once.
fn upstream_request(
    door: &Door,
    upstream: &Upstream,
    path: &str,
    query: Option<&str>,
    received: &HeaderMap,
    betas: &[String],
    body: Vec<u8>,
) -> reqwest::RequestBuilder {
    let mut url = format!("{}{path}", upstream.base);
    if let Some(query) = query {
        url.push('?');
        url.push_str(query);
    }
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    for name in &REQUEST_HEADERS {
        for value in received.get_all(name) {
            headers.append(name, value.clone());
        }
    }
    let mut betas = betas.to_vec();
    if upstream.oauth && !betas.iter().any(|beta| beta == OAUTH_BETA) {
        betas.push(OAUTH_BETA.to_owned());
    }
    if !betas.is_empty() {
        // Each name was checked to be one of the config's, which are header text.
        if let Ok(value) = HeaderValue::from_str(&betas.join(",")) {
            headers.insert("anthropic-beta", value);
        }
    }
    headers.insert(upstream.key.0.clone(), upstream.key.1.clone());
    door.inner.client.post(url).headers(headers).body(body)
}

/// The pieces of an answer, relayed from its exchange to the client.
type Pieces = mpsc::Receiver<io::Result<Bytes>>;

/// The upstream's status, the headers and the pieces of its answer, or none when it failed before them.
type Head = Option<(StatusCode, HeaderMap, Pieces)>;

/// One exchange with the upstream, in a task of its own: it holds its place until its answer is read to its end and
/// counted, whether its client stays or not.
async fn exchange(
    run: Arc<Run>,
    id: u64,
    place: OwnedSemaphorePermit,
    request: reqwest::RequestBuilder,
    head: oneshot::Sender<Head>,
) {
    let end = carry(&run, id, request, head).await;
    let line = run.account(|ledger| ledger.settle(id, end));
    if let Some(line) = line {
        eprintln!("cicada-sandbox door: {line}");
    }
    drop(place);
}

/// Sends the request, relays the answer while its client reads it, and reads it to its end: how it ended. A stream's
/// usage is put in the ledger as it comes, so the budget sees its input; a JSON body's once read whole.
async fn carry(run: &Run, id: u64, request: reqwest::RequestBuilder, head: oneshot::Sender<Head>) -> End {
    let mut upstream = match request.send().await {
        Ok(upstream) => upstream,
        Err(why) => {
            // The error names the URL, never a header.
            eprintln!("cicada-sandbox door: the upstream failed before its answer: {why}");
            let unreachable = why.is_connect();
            if let Some(flight) = run.ledger().flight(id) {
                flight.answered = Some(StatusCode::BAD_GATEWAY.as_u16());
            }
            let _ = head.send(None);
            return if unreachable { End::Unreachable } else { End::Failed };
        }
    };
    let status = upstream.status();
    let stream = upstream
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
    let counted = {
        let mut ledger = run.ledger();
        match ledger.flight(id) {
            Some(flight) => {
                flight.status = Some(status.as_u16());
                flight.answered = Some(status.as_u16());
                flight.stream = stream;
                flight.messages && status.is_success()
            }
            None => false,
        }
    };
    let mut headers = HeaderMap::new();
    for name in &RESPONSE_HEADERS {
        for value in upstream.headers().get_all(name) {
            headers.append(name, value.clone());
        }
    }
    let (pieces, relayed) = mpsc::channel(RELAY_PIECES);
    let mut pieces = head.send(Some((status, headers, relayed))).is_ok().then_some(pieces);
    let mut sse = Sse::default();
    let mut progress = Progress::default();
    let mut body = Vec::new();
    let mut whole = true;
    let end = loop {
        match upstream.chunk().await {
            Ok(Some(bytes)) => {
                if counted && stream {
                    let mut changed = false;
                    for event in sse.feed(&bytes) {
                        changed |= progress.event(&event);
                    }
                    if changed {
                        run.account(|ledger| ledger.progress(id, progress));
                    }
                } else if counted && whole {
                    whole = body.len() + bytes.len() <= MAX_BODY;
                    if whole {
                        body.extend_from_slice(&bytes);
                    } else {
                        body = Vec::new();
                    }
                }
                // A client that went away ends the relay, not the exchange.
                if let Some(relay) = &pieces
                    && relay.send(Ok(bytes)).await.is_err()
                {
                    pieces = None;
                }
            }
            Ok(None) => break End::Complete,
            Err(why) => {
                if let Some(relay) = &pieces {
                    let _ = relay.send(Err(io::Error::other(why))).await;
                }
                break End::Failed;
            }
        }
    };
    if counted && !stream && whole && end == End::Complete {
        let usage =
            serde_json::from_slice::<Value>(&body).ok().and_then(|mut body| body.get_mut("usage").map(Value::take));
        if let Some(usage) = usage.filter(Value::is_object) {
            let mut counters = Counters::default();
            counters.read(&usage);
            if let Some(flight) = run.ledger().flight(id) {
                flight.json = Some(counters);
            }
        }
    }
    end
}

/// The client's side of an exchange's relay, as a body's stream.
struct Relay(Pieces);

impl futures_core::Stream for Relay {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(context)
    }
}

/// An error as the API answers one: `{"type": "error", "error": {"type", "message"}}`.
pub(super) fn error(status: StatusCode, kind: &str, message: &str) -> Response {
    let body = json!({"type": "error", "error": {"type": kind, "message": message}});
    (status, [(CONTENT_TYPE, "application/json")], body.to_string()).into_response()
}
