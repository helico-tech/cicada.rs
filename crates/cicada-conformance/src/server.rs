//! The referee's server for one scenario (decision 4): the lease routes, type registration and the actor API routes on
//! the wire format of `cicada::api`, answered by default as a server on a store would, or as the scenario's script
//! says, with every call recorded.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::Response;
use cicada::address::TypeName;
use cicada::api::leases::{
    CompleteTurnRequest, CompleteTurnResponse, LeaseTurnsRequest, LeaseTurnsResponse, ReleaseTurnRequest,
    RenewTurnRequest, RenewTurnResponse, TurnFailureView, TurnLeaseView, TurnMessageView, TurnOutcomeView,
    TurnReportView,
};
use cicada::api::{
    CreateActorRequest, CreateActorResponse, Problem, RegisterTypeRequest, SendRequest, SendResponse, TypeView,
    WatchRequest, WatchView, problem_types,
};
use cicada::contract::Contract;
use cicada::store::MessageId;
use cicada::{ActorAddress, FailureCause};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::record::{Call, Record, Token};

/// The type of the conformance app.
pub(crate) const PROBE: &str = "conformance.probe";

/// `fixtures/worker.json`, read at build time.
const WORKER_JSON: &str = include_str!("../../../fixtures/worker.json");

/// The conformance app of `fixtures/worker.json`: its contract and hash.
pub(crate) struct App {
    pub contract: Contract,
    pub hash: String,
}

/// The conformance app, read once.
pub(crate) static APP: LazyLock<App> = LazyLock::new(|| {
    let file: Value = serde_json::from_str(WORKER_JSON).expect("fixtures/worker.json is JSON");
    let text = file["app"]["contract"].as_str().expect("app.contract is a string");
    let contract = Contract::from_json(&serde_json::from_str(text).expect("app.contract is JSON"))
        .expect("app.contract is a contract");
    let hash = file["app"]["hash"].as_str().expect("app.hash is a string").to_owned();
    App { contract, hash }
});

/// A route whose answers a script can choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// `POST /leases`.
    Lease,
    /// `POST /leases/renew`.
    Renew,
    /// `POST /leases/complete`.
    Complete,
}

/// A lease batch the worker must refuse (W10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BadBatch {
    /// A lease of a type the worker did not ask for.
    Type,
    /// Two leases for one actor.
    Twice,
    /// One lease more than the limit.
    Count,
    /// A TTL of 0.
    Ttl,
}

/// What the referee answers to one call of a [`Route`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reply {
    /// As a server on a store would.
    Default,
    /// Nothing: the call stays open until the worker closes it or the scenario ends.
    Silent,
    /// A problem with this HTTP status.
    Problem(u16),
    /// Lease: a `200` with a lease that does not decode (no `version`).
    Malformed,
    /// Lease: a `307` to a path that must stay unhit.
    Redirect,
    /// Lease: a batch the worker must refuse.
    BadBatch(BadBatch),
    /// Lease: `contractMismatch` for the conformance app.
    Mismatch,
    /// Renew: `renewed` with a cancel request.
    Cancel,
    /// Renew or complete: `leaseLost`.
    LeaseLost,
    /// Complete: `rejected` with a failure of cause `commit`, not retryable; or, with `true`, a retryable one of cause
    /// `handler`, which breaks the protocol.
    Rejected(bool),
    /// Complete: a `200` with a result no version knows.
    Unknown,
}

/// The message of the turn a scenario hands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Msg {
    /// `Ping`.
    Ping,
    /// `Sleep` for this many milliseconds, with a probe of the referee.
    Sleep(u64),
    /// `Fail`.
    Fail,
    /// `Send` of this many messages to `conformance.probe/b`.
    Send(u32),
}

/// The reason of a `Fail` the referee sends.
pub(crate) const FAIL_REASON: &str = "conformance: Fail";

/// The failure of a [`Reply::Rejected`].
pub(crate) fn rejection(retryable: bool) -> TurnFailureView {
    if retryable {
        TurnFailureView { cause: FailureCause::Handler, retryable: true, reason: "rejected by the referee".into() }
    } else {
        TurnFailureView { cause: FailureCause::Commit, retryable: false, reason: "rejected by the referee".into() }
    }
}

/// How one scenario's server answers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Setup {
    /// The TTL of every grant and renewal.
    pub ttl: Duration,
    /// The one turn the first lease request gets, if any.
    pub turn: Option<Msg>,
    /// The answer to the call `n` (from 0) of a route.
    pub script: fn(Route, usize) -> Reply,
}

/// A lease the referee handed out.
struct Lease {
    held: bool,
    message_id: MessageId,
    version: i64,
}

struct Inner {
    record: Record,
    turn: Option<Msg>,
    epoch: i64,
    seq: i64,
    leases: HashMap<(String, i64), Lease>,
    counts: HashMap<&'static str, usize>,
}

struct Shared {
    start: Instant,
    base: String,
    token: String,
    setup: Setup,
    inner: Mutex<Inner>,
}

impl Shared {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The server of one scenario, on `127.0.0.1` and a port of its own. Dropping it stops serving.
pub(crate) struct Server {
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        // Silent calls never end on their own: no graceful shutdown.
        self.task.abort();
    }
}

impl Server {
    /// Binds a fresh port and serves `setup`, expecting `token`; times count from `start`.
    pub async fn start(setup: Setup, token: String, start: Instant) -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        let inner = Inner {
            record: Record::default(),
            turn: setup.turn,
            epoch: 0,
            seq: 0,
            leases: HashMap::new(),
            counts: HashMap::new(),
        };
        let shared = Arc::new(Shared { start, base, token, setup, inner: Mutex::new(inner) });
        let app = axum::Router::new().fallback(handle).with_state(shared.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(Self { shared, task })
    }

    /// The base URL, `CICADA_SERVER`.
    pub fn url(&self) -> &str {
        &self.shared.base
    }

    /// A copy of the record so far.
    pub fn record(&self) -> Record {
        self.shared.inner().record.clone()
    }
}

/// What the referee sends back.
enum Answer {
    Silent,
    Send { status: u16, body: Option<Value>, problem: bool, location: Option<String> },
}

fn json_answer(status: u16, body: &impl Serialize) -> Answer {
    Answer::Send {
        status,
        body: Some(serde_json::to_value(body).expect("a body encodes")),
        problem: false,
        location: None,
    }
}

fn problem(status: u16, problem_type: &str, detail: impl Into<String>) -> Answer {
    let title = StatusCode::from_u16(status).ok().and_then(|s| s.canonical_reason()).unwrap_or("Error");
    let body = Problem {
        problem_type: problem_type.to_owned(),
        title: title.to_owned(),
        status,
        detail: Some(detail.into()),
        instance: None,
    };
    Answer::Send {
        status,
        body: Some(serde_json::to_value(body).expect("a problem encodes")),
        problem: true,
        location: None,
    }
}

fn no_content() -> Answer {
    Answer::Send { status: 204, body: None, problem: false, location: None }
}

fn bad_request(why: impl std::fmt::Display) -> Answer {
    problem(400, problem_types::BAD_REQUEST, why.to_string())
}

fn decode<T: DeserializeOwned>(body: &Bytes) -> Result<T, Answer> {
    serde_json::from_slice(body).map_err(bad_request)
}

/// Marks a silent call cut when the worker closes it: the server drops the handler then.
struct Cut {
    shared: Arc<Shared>,
    index: usize,
}

impl Drop for Cut {
    fn drop(&mut self) {
        let at = self.shared.start.elapsed();
        if let Some(call) = self.shared.inner().record.calls.get_mut(self.index) {
            call.cut = Some(at);
        }
    }
}

async fn handle(
    State(shared): State<Arc<Shared>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let at = shared.start.elapsed();
    let token = match headers.get(header::AUTHORIZATION) {
        None => Token::Missing,
        Some(v) if v.as_bytes() == format!("Bearer {}", shared.token).as_bytes() => Token::Matched,
        Some(_) => Token::Wrong,
    };
    let recorded = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()))
    };
    let path = uri.path().to_owned();
    let (index, answer) = {
        let mut inner = shared.inner();
        inner.record.calls.push(Call {
            at,
            method: method.to_string(),
            path: path.clone(),
            token,
            body: recorded,
            status: None,
            answer: Value::Null,
            answered: None,
            cut: None,
        });
        let index = inner.record.calls.len() - 1;
        (index, dispatch(&shared, &mut inner, &method, &path, &body))
    };
    let (status, body, problem, location) = match answer {
        Answer::Silent => {
            let _cut = Cut { shared, index };
            std::future::pending::<()>().await;
            unreachable!("a silent call is never answered")
        }
        Answer::Send { status, body, problem, location } => (status, body, problem, location),
    };
    {
        let mut inner = shared.inner();
        let answered = shared.start.elapsed();
        let call = &mut inner.record.calls[index];
        call.status = Some(status);
        call.answer = body.clone().unwrap_or(Value::Null);
        call.answered = Some(answered);
    }
    let mut response = Response::builder().status(status);
    if let Some(location) = location {
        response = response.header(header::LOCATION, location);
    }
    match body {
        Some(body) => {
            let kind = if problem { "application/problem+json" } else { "application/json" };
            response = response.header(header::CONTENT_TYPE, HeaderValue::from_static(kind));
            response.body(Body::from(body.to_string())).expect("a response builds")
        }
        None => response.body(Body::empty()).expect("a response builds"),
    }
}

fn dispatch(shared: &Shared, inner: &mut Inner, method: &Method, path: &str, body: &Bytes) -> Answer {
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method.as_str(), segments.as_slice()) {
        ("POST", ["probe", .., "start" | "end"]) => no_content(),
        ("GET", ["types"]) => json_answer(200, &json!({ "items": [probe_view()] })),
        ("GET", ["types", name]) if *name == PROBE => json_answer(200, &probe_view()),
        ("GET", ["types", name]) => problem(404, problem_types::NO_SUCH_TYPE, format!("No type named {name}")),
        ("PUT", ["types", name]) => register(name, body),
        ("POST", ["leases"]) => scripted(shared, inner, Route::Lease, body),
        ("POST", ["leases", "renew"]) => scripted(shared, inner, Route::Renew, body),
        ("POST", ["leases", "complete"]) => scripted(shared, inner, Route::Complete, body),
        ("POST", ["leases", "release"]) => match decode::<ReleaseTurnRequest>(body) {
            Ok(request) => {
                if let Some(lease) = inner.leases.get_mut(&(request.actor.to_string(), request.epoch)) {
                    lease.held = false;
                }
                no_content()
            }
            Err(answer) => answer,
        },
        ("PUT", ["actors", ..]) => match (address(path, ""), decode::<CreateActorRequest>(body)) {
            (Ok(address), Ok(_)) => json_answer(201, &CreateActorResponse { address, created: true }),
            (Err(answer), _) | (_, Err(answer)) => answer,
        },
        ("POST", ["actors", .., "messages"]) => match (address(path, "/messages"), decode::<SendRequest>(body)) {
            (Ok(_), Ok(request)) => {
                let id = request.id.unwrap_or_else(MessageId::random);
                json_answer(202, &SendResponse { id, deliver_at: Some(chrono::Utc::now()) })
            }
            (Err(answer), _) | (_, Err(answer)) => answer,
        },
        ("PUT", ["watches"]) => match decode::<WatchRequest>(body) {
            Ok(request) => json_answer(201, &WatchView { target: request.target, watcher: request.watcher }),
            Err(answer) => answer,
        },
        _ => problem(404, problem_types::NOT_FOUND, format!("No route {method} {path}")),
    }
}

/// The address in `/actors/{address}{suffix}`.
fn address(path: &str, suffix: &str) -> Result<ActorAddress, Answer> {
    let text = path.strip_prefix("/actors/").and_then(|p| p.strip_suffix(suffix)).unwrap_or_default();
    ActorAddress::parse(text).map_err(bad_request)
}

fn probe_view() -> TypeView {
    let contract = &APP.contract;
    TypeView {
        name: PROBE.to_owned(),
        hash: APP.hash.clone(),
        state: contract.state_schema().clone(),
        messages: contract.message_schemas().clone(),
        version: contract.version(),
        base_version: contract.base_version(),
        create_on_send: contract.create_on_send().cloned(),
        paused: false,
    }
}

/// `PUT /types/{name}`: the conformance app with its hash is registered; any other contract under its name conflicts.
fn register(name: &str, body: &Bytes) -> Answer {
    let request = match decode::<RegisterTypeRequest>(body) {
        Ok(request) => request,
        Err(answer) => return answer,
    };
    let type_name = match TypeName::parse(name) {
        Ok(type_name) => type_name,
        Err(e) => return bad_request(e),
    };
    let versions = (request.version.unwrap_or(1), request.base_version.unwrap_or(0));
    let contract = Contract::new(type_name, request.state, request.messages)
        .with_create_on_send(request.create_on_send)
        .versioned(versions.0, versions.1);
    if name == PROBE && contract.hash() != APP.hash {
        let detail = format!("{PROBE} is registered as {}, the request has {}", APP.hash, contract.hash());
        return problem(409, problem_types::CONTRACT_CONFLICT, detail);
    }
    let view = TypeView {
        name: name.to_owned(),
        hash: contract.hash().to_owned(),
        state: contract.state_schema().clone(),
        messages: contract.message_schemas().clone(),
        version: contract.version(),
        base_version: contract.base_version(),
        create_on_send: contract.create_on_send().cloned(),
        paused: false,
    };
    json_answer(200, &view)
}

fn scripted(shared: &Shared, inner: &mut Inner, route: Route, body: &Bytes) -> Answer {
    let key = match route {
        Route::Lease => "lease",
        Route::Renew => "renew",
        Route::Complete => "complete",
    };
    let count = inner.counts.entry(key).or_default();
    let n = *count;
    *count += 1;
    let reply = (shared.setup.script)(route, n);
    match (route, reply) {
        (_, Reply::Silent) => Answer::Silent,
        (_, Reply::Problem(status)) => {
            let kind = match status {
                401 => problem_types::UNAUTHORIZED,
                403 => problem_types::FORBIDDEN,
                503 => problem_types::STORE_UNAVAILABLE,
                _ => problem_types::INTERNAL_ERROR,
            };
            problem(status, kind, "answered so by the referee")
        }
        (Route::Lease, reply) => lease(shared, inner, reply, body),
        (Route::Renew, reply) => renew(shared, inner, reply, body),
        (Route::Complete, reply) => complete(inner, reply, body),
    }
}

impl Inner {
    /// A lease of `actor` for `message` with `ttl`, recorded as held.
    fn grant(&mut self, base: &str, actor: &str, message: Msg, ttl: Duration) -> TurnLeaseView {
        self.epoch += 1;
        self.seq += 1;
        let epoch = self.epoch;
        let actor = ActorAddress::parse(actor).expect("the referee's addresses parse");
        let (message_type, payload) = match message {
            Msg::Ping => ("Ping", json!({})),
            Msg::Sleep(ms) => ("Sleep", json!({ "ms": ms, "probe": format!("{base}/probe/{epoch}") })),
            Msg::Fail => ("Fail", json!({ "reason": FAIL_REASON })),
            Msg::Send(count) => ("Send", json!({ "to": format!("{PROBE}/b"), "count": count })),
        };
        let now = chrono::Utc::now();
        let id = MessageId::random();
        self.leases.insert((actor.to_string(), epoch), Lease { held: true, message_id: id.clone(), version: 1 });
        TurnLeaseView {
            actor: actor.clone(),
            epoch,
            message: TurnMessageView {
                id,
                to: actor,
                from: None,
                message_type: message_type.to_owned(),
                payload,
                deliver_at: now,
                correlation_id: None,
                headers: BTreeMap::new(),
                seq: self.seq,
                attempt: 1,
                failures: 0,
                lost_claims: 0,
                last_error: None,
                retry: None,
                caused_by: None,
                retention: None,
                notification: false,
            },
            state: json!({ "pings": 0 }),
            version: 1,
            claimed_at: now,
            lease_until: now + ttl,
            ttl,
        }
    }
}

fn lease(shared: &Shared, inner: &mut Inner, reply: Reply, body: &Bytes) -> Answer {
    let request = match decode::<LeaseTurnsRequest>(body) {
        Ok(request) => request,
        Err(answer) => return answer,
    };
    let requested = request.types.iter().find(|(name, _)| name.as_str() == PROBE).map(|(_, hash)| hash.clone());
    let ttl = shared.setup.ttl;
    let base = shared.base.as_str();
    let mismatch = |requested: String| {
        let type_name = TypeName::parse(PROBE).expect("the probe's name parses");
        json_answer(
            200,
            &LeaseTurnsResponse::ContractMismatch { type_name, registered: Some(APP.hash.clone()), requested },
        )
    };
    match reply {
        Reply::Mismatch => {
            // A hash that differs from what the worker asked for.
            let type_name = TypeName::parse(PROBE).expect("the probe's name parses");
            let registered = Some(format!("sha256:{}", "0".repeat(64)));
            let requested = requested.unwrap_or_else(|| APP.hash.clone());
            json_answer(200, &LeaseTurnsResponse::ContractMismatch { type_name, registered, requested })
        }
        Reply::Redirect => Answer::Send {
            status: 307,
            body: None,
            problem: false,
            location: Some(format!("{base}/redirected/leases")),
        },
        Reply::Malformed => {
            let mut lease = serde_json::to_value(inner.grant(base, &format!("{PROBE}/m"), Msg::Sleep(1000), ttl))
                .expect("a lease encodes");
            lease.as_object_mut().expect("a lease is an object").remove("version");
            json_answer(200, &json!({ "result": "leased", "leases": [lease] }))
        }
        Reply::BadBatch(kind) => {
            let sleep = Msg::Sleep(1000);
            let leases = match kind {
                BadBatch::Type => vec![inner.grant(base, "conformance.other/x", sleep, ttl)],
                BadBatch::Twice => {
                    vec![
                        inner.grant(base, &format!("{PROBE}/t"), sleep, ttl),
                        inner.grant(base, &format!("{PROBE}/t"), sleep, ttl),
                    ]
                }
                BadBatch::Count => {
                    (0..=request.limit).map(|n| inner.grant(base, &format!("{PROBE}/t{n}"), sleep, ttl)).collect()
                }
                BadBatch::Ttl => vec![inner.grant(base, &format!("{PROBE}/t"), sleep, Duration::ZERO)],
            };
            json_answer(200, &LeaseTurnsResponse::Leased { leases })
        }
        _ => match requested {
            Some(hash) if hash != APP.hash => mismatch(hash),
            Some(_) if request.limit > 0 => {
                let leases = inner.turn.take().map(|m| inner.grant(base, &format!("{PROBE}/t"), m, ttl));
                json_answer(200, &LeaseTurnsResponse::Leased { leases: leases.into_iter().collect() })
            }
            _ => json_answer(200, &LeaseTurnsResponse::Leased { leases: Vec::new() }),
        },
    }
}

fn renew(shared: &Shared, inner: &mut Inner, reply: Reply, body: &Bytes) -> Answer {
    let request = match decode::<RenewTurnRequest>(body) {
        Ok(request) => request,
        Err(answer) => return answer,
    };
    let held = inner.leases.get(&(request.actor.to_string(), request.epoch)).is_some_and(|l| l.held);
    if !held || reply == Reply::LeaseLost {
        return json_answer(200, &RenewTurnResponse::LeaseLost);
    }
    let ttl = shared.setup.ttl;
    let lease_until = chrono::Utc::now() + ttl;
    json_answer(200, &RenewTurnResponse::Renewed { lease_until, ttl, cancel_requested: reply == Reply::Cancel })
}

fn complete(inner: &mut Inner, reply: Reply, body: &Bytes) -> Answer {
    let request = match decode::<CompleteTurnRequest>(body) {
        Ok(request) => request,
        Err(answer) => return answer,
    };
    let key = (request.actor.to_string(), request.epoch);
    let Some(lease) = inner.leases.get_mut(&key).filter(|l| l.held && l.message_id == request.message_id) else {
        return json_answer(200, &CompleteTurnResponse::LeaseLost);
    };
    match reply {
        Reply::LeaseLost => return json_answer(200, &CompleteTurnResponse::LeaseLost),
        Reply::Rejected(retryable) => {
            return json_answer(200, &CompleteTurnResponse::Rejected { failure: rejection(retryable) });
        }
        Reply::Unknown => return json_answer(200, &json!({ "result": "deferred", "until": "later" })),
        _ => {}
    }
    lease.held = false;
    let version = lease.version;
    let message_id = lease.message_id.clone();
    let (outcome, cause, version, sends) = match request.report {
        TurnReportView::Returned { state, effects } => {
            let version =
                if matches!(state, cicada::api::leases::StateReportView::Set { .. }) { version + 1 } else { version };
            (TurnOutcomeView::Done, None, version, effects.sends)
        }
        TurnReportView::Failed { cause, reason, .. } => {
            (TurnOutcomeView::Failed { error: reason }, Some(cause), version, Vec::new())
        }
        TurnReportView::Cancelled {} => (TurnOutcomeView::Cancelled, None, version, Vec::new()),
    };
    let now = chrono::Utc::now();
    let sent = sends
        .into_iter()
        .map(|s| {
            inner.seq += 1;
            TurnMessageView {
                id: s.id,
                to: s.to,
                from: Some(request.actor.clone()),
                message_type: s.message_type,
                payload: s.payload,
                deliver_at: now,
                correlation_id: s.correlation_id,
                headers: s.headers,
                seq: inner.seq,
                attempt: 0,
                failures: 0,
                lost_claims: 0,
                last_error: None,
                retry: s.retry,
                caused_by: Some(message_id.clone()),
                retention: s.retention,
                notification: false,
            }
        })
        .collect();
    json_answer(200, &CompleteTurnResponse::Completed { outcome, cause, version, sent, cancelled: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_script(_: Route, _: usize) -> Reply {
        Reply::Default
    }

    fn setup(turn: Option<Msg>, script: fn(Route, usize) -> Reply) -> Setup {
        Setup { ttl: Duration::from_secs(2), turn, script }
    }

    struct Client {
        http: reqwest::Client,
        base: String,
        token: String,
    }

    impl Client {
        async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
            let mut request = self.http.request(method, format!("{}{path}", self.base)).bearer_auth(&self.token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let text = response.text().await.unwrap();
            (status, if text.is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap() })
        }
    }

    async fn server(setup: Setup) -> (Server, Client) {
        let token = "a".repeat(64);
        let server = Server::start(setup, token.clone(), Instant::now()).await.unwrap();
        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        let client = Client { http, base: server.url().to_owned(), token };
        (server, client)
    }

    fn lease_request(hash: &str) -> Value {
        json!({ "owner": "w-1", "types": { PROBE: hash }, "limit": 4 })
    }

    #[test]
    fn the_app_of_the_fixture_has_its_hash() {
        assert_eq!(APP.contract.hash(), APP.hash);
        assert_eq!(APP.contract.type_name().as_str(), PROBE);
    }

    #[tokio::test]
    async fn the_registry_holds_the_app_and_refuses_another_contract_under_its_name() {
        let (server, client) = server(setup(None, default_script)).await;
        let (status, body) = client.call(reqwest::Method::GET, "/types", None).await;
        assert_eq!((status, body["items"][0]["hash"].as_str()), (200, Some(APP.hash.as_str())));
        let request = json!({ "state": APP.contract.state_schema(), "messages": APP.contract.message_schemas() });
        let (status, body) = client.call(reqwest::Method::PUT, "/types/conformance.probe", Some(request)).await;
        assert_eq!((status, body["hash"].as_str()), (200, Some(APP.hash.as_str())));
        let other = json!({ "state": true, "messages": {} });
        let (status, body) = client.call(reqwest::Method::PUT, "/types/conformance.probe", Some(other)).await;
        assert_eq!((status, body["type"].as_str()), (409, Some(problem_types::CONTRACT_CONFLICT)));
        let (status, _) = client.call(reqwest::Method::GET, "/nothing", None).await;
        assert_eq!(status, 404);
        let record = server.record();
        assert_eq!(record.calls.len(), 4);
        assert!(record.calls.iter().all(|c| c.token == Token::Matched && c.answered.is_some()));
        assert_eq!(record.calls[1].body["state"], *APP.contract.state_schema());
    }

    #[tokio::test]
    async fn a_turn_is_leased_renewed_and_completed_once() {
        let (server, client) = server(setup(Some(Msg::Ping), default_script)).await;
        let (status, body) = client.call(reqwest::Method::POST, "/leases", Some(lease_request(&APP.hash))).await;
        assert_eq!((status, body["result"].as_str()), (200, Some("leased")));
        let lease = body["leases"][0].clone();
        let leased: TurnLeaseView = serde_json::from_value(lease.clone()).expect("the lease decodes");
        assert_eq!((leased.message.message_type.as_str(), leased.ttl), ("Ping", Duration::from_secs(2)));
        let (_, empty) = client.call(reqwest::Method::POST, "/leases", Some(lease_request(&APP.hash))).await;
        assert_eq!(empty["leases"], json!([]), "the turn is handed out once");

        let target = json!({ "actor": lease["actor"], "epoch": lease["epoch"] });
        let (status, renewed) = client.call(reqwest::Method::POST, "/leases/renew", Some(target.clone())).await;
        assert_eq!(
            (status, renewed["result"].as_str(), renewed["cancelRequested"].as_bool()),
            (200, Some("renewed"), Some(false))
        );
        let complete = json!({
            "actor": lease["actor"], "epoch": lease["epoch"], "messageId": lease["message"]["id"],
            "report": { "kind": "returned", "state": { "kind": "set", "value": { "pings": 1 } }, "effects": {} },
        });
        let (status, done) = client.call(reqwest::Method::POST, "/leases/complete", Some(complete.clone())).await;
        assert_eq!((status, done["result"].as_str(), done["version"].as_i64()), (200, Some("completed"), Some(2)));
        let (_, again) = client.call(reqwest::Method::POST, "/leases/complete", Some(complete)).await;
        assert_eq!(again["result"], "leaseLost");
        let (status, _) = client.call(reqwest::Method::POST, "/leases/release", Some(target)).await;
        assert_eq!(status, 204);

        let record = server.record();
        let grant = record.grant().unwrap();
        assert_eq!(record.completions(&grant).count(), 2);
        assert_eq!(record.bound(&grant), record.renewals(&grant).next().unwrap().answered.unwrap() + grant.ttl);
    }

    #[tokio::test]
    async fn a_lease_request_with_another_hash_gets_a_mismatch() {
        let (_server, client) = server(setup(Some(Msg::Ping), default_script)).await;
        let (_, body) = client.call(reqwest::Method::POST, "/leases", Some(lease_request("sha256:x"))).await;
        assert_eq!((body["result"].as_str(), body["requested"].as_str()), (Some("contractMismatch"), Some("sha256:x")));
    }

    #[tokio::test]
    async fn a_script_chooses_faults() {
        fn script(route: Route, n: usize) -> Reply {
            match (route, n) {
                (Route::Lease, 0) => Reply::Redirect,
                (Route::Lease, 1) => Reply::Problem(401),
                (Route::Lease, 2) => Reply::Malformed,
                (Route::Lease, 3) => Reply::BadBatch(BadBatch::Count),
                _ => Reply::Default,
            }
        }
        let (server, client) = server(setup(None, script)).await;
        let request = || Some(lease_request(&APP.hash));
        let response = client.http.post(format!("{}/leases", client.base)).json(&lease_request(&APP.hash)).send().await;
        let response = response.unwrap();
        assert_eq!(response.status().as_u16(), 307);
        assert!(response.headers()[header::LOCATION].to_str().unwrap().ends_with("/redirected/leases"));
        assert_eq!(client.call(reqwest::Method::POST, "/leases", request()).await.0, 401);
        let (_, malformed) = client.call(reqwest::Method::POST, "/leases", request()).await;
        assert!(serde_json::from_value::<LeaseTurnsResponse>(malformed).is_err(), "a malformed lease does not decode");
        let (_, batch) = client.call(reqwest::Method::POST, "/leases", request()).await;
        assert_eq!(batch["leases"].as_array().unwrap().len(), 5, "one more than the limit");
        assert_eq!(server.record().calls[0].token, Token::Missing);
    }

    #[tokio::test]
    async fn a_silent_call_cut_by_the_worker_is_recorded() {
        fn script(_: Route, _: usize) -> Reply {
            Reply::Silent
        }
        let (server, client) = server(setup(None, script)).await;
        let http = reqwest::Client::builder().timeout(Duration::from_millis(300)).build().unwrap();
        let sent = http.post(format!("{}/leases", client.base)).json(&lease_request(&APP.hash)).send().await;
        assert!(sent.is_err(), "the call times out");
        tokio::time::sleep(Duration::from_millis(200)).await;
        let call = server.record().calls[0].clone();
        assert_eq!((call.status, call.answered), (None, None));
        let cut = call.cut.expect("the server saw the call closed");
        assert!(cut >= call.at + Duration::from_millis(250), "{cut:?} after {:?}", call.at);
    }

    #[tokio::test]
    async fn the_actor_api_answers_success_and_probes_need_no_token() {
        let (server, client) = server(setup(None, default_script)).await;
        let (status, created) = client
            .call(reqwest::Method::PUT, "/actors/conformance.probe/a", Some(json!({ "state": { "pings": 0 } })))
            .await;
        assert_eq!((status, created["created"].as_bool()), (201, Some(true)));
        let send = json!({ "type": "Ping", "payload": {} });
        let (status, _) = client.call(reqwest::Method::POST, "/actors/conformance.probe/a/messages", Some(send)).await;
        assert_eq!(status, 202);
        let watch = json!({ "target": "conformance.probe/a", "watcher": "conformance.probe/b" });
        assert_eq!(client.call(reqwest::Method::PUT, "/watches", Some(watch)).await.0, 201);
        let response = reqwest::Client::new().post(format!("{}/probe/1/start", client.base)).send().await.unwrap();
        assert_eq!(response.status().as_u16(), 204);
        assert_eq!(server.record().probes("start").count(), 1);
    }
}
