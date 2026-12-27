//! Typed client for the Cicada HTTP API (`cicada_axum::actor_api`), for callers
//! outside the node's process.
//!
//! ```no_run
//! # async fn example() -> Result<(), cicada_client::ClientError> {
//! use cicada_client::ActorClient;
//! # use cicada::prelude::*;
//! # #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)] struct Sync { tenant: String }
//! # impl ActorRef for Sync { const TYPE: &'static str = "sync"; type Message = SyncMsg; }
//! # #[derive(Debug, serde::Serialize, serde::Deserialize, JsonSchema)] #[serde(tag = "type")] enum SyncMsg { Run }
//! # #[derive(serde::Serialize)] struct SyncState { source: String }
//!
//! let actors = ActorClient::new("https://sync.internal");
//! actors.create(&Sync { tenant: "acme".into() }, &SyncState { source: "https://api.acme.test/items".into() }).await?;
//! let receipt = actors.send(&Sync { tenant: "acme".into() }, SyncMsg::Run).await?;
//! actors.status(&receipt.id).await?;   // pending, running, done, failed, …
//! # Ok(())
//! # }
//! ```
//!
//! Refs and messages are the same types the actor types are defined with, and the bodies are those of [`cicada::api`],
//! so client and server cannot disagree on the format. Request bodies leave absent optional fields out, so a node that
//! does not know a field yet still accepts a request that does not set it. The [`reqwest::Client`]'s own configuration
//! (default headers for authentication, timeouts, TLS) applies to every request. Only the streams, such as
//! [`ActorClient::changes`], and the download of a file, [`ActorClient::download_container_file`], override the total
//! request timeout, as their response bodies take long.
//!
//! **Results.** Expected alternatives are values: a missing instance or message is `None`, a create reports whether it
//! [created](CreateActorResponse::created) the instance, a send whether it was a
//! [duplicate](SendReceipt::duplicate), a cancel returns a [`CancelOutcome`]. Every other error response is
//! [`ClientError::Api`] with the server's [`Problem`]; transport failures are [`ClientError::Http`].
//!
//! **Idempotent sends.** Every send carries a client-generated id (unless [`SendOptions::id`] gives one). A send that
//! fails with a transport error or a `503` is retried with the same id, up to [`ActorClient::send_attempts`] attempts,
//! so it is enqueued at most once even when an acknowledgement was lost; the server answers a repeated id with `200`,
//! reported as [`SendReceipt::duplicate`]. To retry later yourself, pass the same id again.
//!
//! **Remote turns** (ADR 0040). `ActorClient` is a [`TurnSource`](cicada::runtime::TurnSource), so a
//! [`Worker`](cicada::runtime::Worker) can run ordinary Rust actors outside the database network with only the URL of
//! a server's full API: see [`turns`] for its requests, timeouts and error mapping.

mod actor_api;
mod changes;
mod containers;
mod flows;
mod projections;
pub mod turns;

use std::fmt;
use std::ops::ControlFlow;
use std::time::Duration;

use cicada::address::{TypeName, percent};
use cicada::api::{
    ActorView, BulkActorsRequest, BulkFailuresRequest, BulkRequest, BulkResponse, CreateActorRequest,
    CreateActorResponse, MailboxMessageView, MessageState, MessageStatusView, MessageView, NodeDetailView,
    NodeListView, NodeView, OutcomeView, PageView, Problem, PurgeResponse, RegisterTypeRequest, ReplaceStateRequest,
    RunningTurnView, SendRequest, SendResponse, ServingNodeView, StatsView, TypeListView, TypeView, WatchRequest,
    WatchView, WorkerDetailView, WorkerListView, WorkerView, problem_types,
};
use cicada::contract::Contract;
use cicada::runtime::ActorApiError;
use cicada::runtime::wait::{self, Wait};
use cicada::store::{MessageId, NodeId, RemoveTypeResult};
use cicada::time::{Timestamp, format_instant};
use cicada::{
    ActorAddress, ActorFilter, ActorRef, CreateOptions, MessageFilter, OutcomesQuery, SendOptions, WatchTarget, message,
};
use reqwest::{Method, StatusCode, Url};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use actor_api::HttpActorApi;
pub use changes::{Change, ChangeStream, ChangeStreamError, ProjectionChange, ProjectionChangeStream};
pub use containers::{ContainerFile, ContainerLogEvent, ContainerLogFollow, ContainerLogQuery, ContainersQuery};
pub use flows::FlowRunsQuery;
pub use projections::RowsQuery;

/// A failed call.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The API answered with an error: the RFC 9457 problem it sent ([`Problem::problem_type`] is one of
    /// [`problem_types`]), or one made up from the status for a response without a problem body (type
    /// `about:blank`, e.g. a `401` of the host's authentication).
    #[error("{} {}{}", .0.status, .0.title, .0.detail.as_deref().map(|d| format!(": {d}")).unwrap_or_default())]
    Api(Problem),
    /// The request could not be sent or its response not read.
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    /// A success response whose body is not what the API sends. For [`ActorClient::changes`], also a missing or
    /// wrong content type on a `200`, or no response headers within 10 s. For a listing of actors with labels, also a
    /// `200` without `Cicada-Label-Filter: applied`: the server ignored the filter.
    #[error("Unexpected response body: {0}")]
    Body(String),
    /// The request cannot be made: a ref, message or state that cannot be encoded, or an address this
    /// client cannot put into a URL.
    #[error("{0}")]
    Invalid(String),
}

impl ClientError {
    /// The HTTP status of an [`Self::Api`] error.
    pub fn status(&self) -> Option<u16> {
        self.problem().map(|p| p.status)
    }

    /// The problem of an [`Self::Api`] error.
    pub fn problem(&self) -> Option<&Problem> {
        match self {
            ClientError::Api(p) => Some(p),
            _ => None,
        }
    }
}

/// Result of a client call.
pub type ClientResult<T> = Result<T, ClientError>;

/// Acknowledgement of a send: the core's [`cicada::runtime::SendReceipt`]; `duplicate` is true when the server had
/// already accepted the id (`200`), e.g. on a retried send. Query the id with [`ActorClient::status`].
pub use cicada::runtime::SendReceipt;

/// Result of [`ActorClient::cancel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOutcome {
    /// The message was pending and is now cancelled (`204`).
    Cancelled,
    /// The message is being handled (`409`).
    Running,
    /// The message already has an outcome (`409`).
    AlreadyFinished,
    /// Unknown id, or past retention (`404`).
    NotFound,
}

/// A response with its body read.
struct Answer {
    status: StatusCode,
    text: String,
    applied: AppliedFilters,
}

/// The filters that a listing of actors says it applied, each by its header.
#[derive(Clone, Copy, Default)]
struct AppliedFilters {
    /// `Cicada-Label-Filter: applied`.
    labels: bool,
    /// `Cicada-Paused-Filter: applied`.
    paused: bool,
}

impl Answer {
    fn decode<T: DeserializeOwned>(&self) -> ClientResult<T> {
        serde_json::from_str(&self.text).map_err(|e| ClientError::Body(format!("{e}: {}", self.text)))
    }

    fn ok<T: DeserializeOwned>(&self) -> ClientResult<T> {
        if self.status == StatusCode::OK { self.decode() } else { Err(self.failure()) }
    }

    /// The problem in this error response, or one made up from the status when the body is not a problem.
    fn problem(&self) -> Problem {
        serde_json::from_str(&self.text).unwrap_or_else(|_| Problem {
            detail: Some(self.text.clone()).filter(|t| !t.trim().is_empty()),
            ..Self::status_problem(self.status)
        })
    }

    fn status_problem(status: StatusCode) -> Problem {
        Problem {
            problem_type: "about:blank".to_owned(),
            title: status.canonical_reason().unwrap_or("Unknown status").to_owned(),
            status: status.as_u16(),
            detail: None,
            instance: None,
        }
    }

    fn failure(&self) -> ClientError {
        ClientError::Api(self.problem())
    }

    /// A 404 that is the API's own answer of kind `expected` means "absent" (`None`); any other 404 (e.g. a wrong base
    /// URL) is an error.
    fn absent<T>(&self, expected: &str) -> ClientResult<Option<T>> {
        let problem = self.problem();
        if problem.problem_type == expected { Ok(None) } else { Err(ClientError::Api(problem)) }
    }
}

/// Typed client for the actor HTTP API. Cheap to clone; clones share the connection pool.
#[derive(Clone)]
pub struct ActorClient {
    base: String,
    http: reqwest::Client,
    send_attempts: u32,
    retry_delay: Duration,
    turn_timeout: Duration,
}

impl fmt::Debug for ActorClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut base = Url::parse(&self.base).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
        if let Some(url) = &mut base {
            let _ = url.set_password(None);
            let _ = url.set_username("");
            url.set_query(None);
            url.set_fragment(None);
        }
        let base = base.as_ref().map_or("<invalid URL>", |url| url.as_str().trim_end_matches('/'));
        // reqwest's Debug includes default headers, which may carry credentials.
        f.debug_struct("ActorClient")
            .field("base", &base)
            .field("send_attempts", &self.send_attempts)
            .field("retry_delay", &self.retry_delay)
            .field("turn_timeout", &self.turn_timeout)
            .finish_non_exhaustive()
    }
}

/// The body of `PUT /types/{name}` for `contract`: its schemas, and its versions only when they are not 1 and 0, so a
/// server before 0.34.0 takes a contract at the defaults, and its first state only when it has one.
pub(crate) fn register_request(contract: &Contract) -> RegisterTypeRequest {
    RegisterTypeRequest {
        state: contract.state_schema().clone(),
        messages: contract.message_schemas().clone(),
        version: Some(contract.version()).filter(|v| *v != 1),
        base_version: Some(contract.base_version()).filter(|v| *v != 0),
        create_on_send: contract.create_on_send().cloned(),
    }
}
impl ActorClient {
    /// A client for the API mounted at `base_url` (e.g. `http://node:8080` or `http://node:8080/internal`), on a new
    /// [`reqwest::Client`].
    pub fn new(base_url: impl AsRef<str>) -> Self {
        Self::with_client(base_url, reqwest::Client::new())
    }

    /// A client for the API mounted at `base_url` on `http`, whose configuration (authentication headers, timeouts,
    /// TLS) applies to every request, with a total timeout override for the streams, such as
    /// [`Self::changes`], and the download of a file.
    pub fn with_client(base_url: impl AsRef<str>, http: reqwest::Client) -> Self {
        Self {
            base: base_url.as_ref().trim_end_matches('/').to_owned(),
            http,
            send_attempts: 3,
            retry_delay: Duration::from_millis(200),
            turn_timeout: Duration::from_secs(10),
        }
    }

    /// Total attempts of a send on transport errors and `503`; default 3.
    ///
    /// # Panics
    ///
    /// When `attempts` is zero.
    pub fn send_attempts(mut self, attempts: u32) -> Self {
        assert!(attempts >= 1, "send_attempts must be at least 1");
        self.send_attempts = attempts;
        self
    }

    /// Pause before the second attempt of a send, doubled for each further one; default 200 ms.
    pub fn retry_delay(mut self, delay: Duration) -> Self {
        self.retry_delay = delay;
        self
    }

    /// The longest a lease, renewal, release or completion of the [`TurnSource`](cicada::runtime::TurnSource) may take,
    /// from sending the request to reading the whole response; default 10 s. A shorter timeout of the
    /// [`reqwest::Client`] still applies; the other methods keep the client's own settings.
    ///
    /// # Panics
    ///
    /// When `timeout` is zero.
    pub fn turn_timeout(mut self, timeout: Duration) -> Self {
        assert!(!timeout.is_zero(), "turn_timeout must be positive");
        self.turn_timeout = timeout;
        self
    }

    // ---- instances ----

    /// Creates the instance at `address` with `state` (`PUT /actors/{path}`). Idempotent: an existing instance is left
    /// untouched and reported with `created == false`. Errors: `404` when no type matches, `422 invalid-state` when the
    /// state is refused (it is `null`, does not match the registered state schema, or the node hosts the type and
    /// cannot decode it); the problem's detail says why.
    pub async fn create_actor(&self, address: &ActorAddress, state: Value) -> ClientResult<CreateActorResponse> {
        self.create_actor_with(address, state, CreateOptions::default()).await
    }

    /// [`Self::create_actor`] with `options`, such as a pin (ADR 0052), sent as `pinnedTo`, or labels (ADR 0098), sent as
    /// `labels`. A pin or labels beyond their bounds are a `400`; a server older than 0.34.0 answers labels with a `400`
    /// too. An instance that exists already keeps its own pin and labels and the response does not show them: read them
    /// with [`Self::get_actor`].
    pub async fn create_actor_with(
        &self,
        address: &ActorAddress,
        state: Value,
        options: CreateOptions,
    ) -> ClientResult<CreateActorResponse> {
        let body = encode(&CreateActorRequest { state, pinned_to: options.pinned_to, labels: options.labels })?;
        let answer = self.call(Method::PUT, self.url(&http_path(address)?, &[])?, Some(body)).await?;
        match answer.status {
            StatusCode::CREATED | StatusCode::OK => answer.decode(),
            _ => Err(answer.failure()),
        }
    }

    /// Creates `r` with `state`; see [`Self::create_actor`].
    pub async fn create<R: ActorRef, S: Serialize + ?Sized>(
        &self,
        r: &R,
        state: &S,
    ) -> ClientResult<CreateActorResponse> {
        self.create_with(r, state, CreateOptions::default()).await
    }

    /// Creates `r` with `state` and `options`; see [`Self::create_actor_with`].
    pub async fn create_with<R: ActorRef, S: Serialize + ?Sized>(
        &self,
        r: &R,
        state: &S,
        options: CreateOptions,
    ) -> ClientResult<CreateActorResponse> {
        let state = serde_json::to_value(state)
            .map_err(|e| ClientError::Invalid(format!("The initial state cannot be encoded: {e}")))?;
        self.create_actor_with(&address_of(r)?, state, options).await
    }

    /// Snapshot of the instance at `address` (`GET /actors/{path}`), or `None` when it does not exist.
    pub async fn get_actor(&self, address: &ActorAddress) -> ClientResult<Option<ActorView>> {
        actor_view(&self.call(Method::GET, self.url(&http_path(address)?, &[])?, None).await?)
    }

    /// Snapshot of `r`; see [`Self::get_actor`].
    pub async fn get<R: ActorRef>(&self, r: &R) -> ClientResult<Option<ActorView>> {
        self.get_actor(&address_of(r)?).await
    }

    /// The state of `r` decoded as `S`, or `None` when the instance does not exist.
    pub async fn state<R: ActorRef, S: DeserializeOwned>(&self, r: &R) -> ClientResult<Option<S>> {
        self.get(r).await?.map(decode_state).transpose()
    }

    /// Reads the state of `r` until `until` gives a value, and returns that value, as `ActorSystem::wait_state` does on a
    /// node. At once when the state fits already.
    ///
    /// An actor that does not exist, at the first read or a later one, is [`ActorApiError::NoSuchInstance`]: this does
    /// not wait for one to appear. A state that does not decode as `S` is [`ActorApiError::Fatal`], and so is a refused
    /// token.
    ///
    /// [`ActorApiError::TimedOut`] when `timeout` passes first. The reads and the timeout are those of
    /// [`Self::wait_outcome`]; a state that came and went between two reads is not seen.
    pub async fn wait_state<R: ActorRef, S: DeserializeOwned, T>(
        &self,
        r: &R,
        timeout: Duration,
        until: impl FnMut(S) -> Option<T>,
    ) -> Result<T, ActorApiError> {
        let address = r.address().map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        wait::wait_state(self, &address, timeout, until).await
    }

    /// Admin delete (`DELETE /actors/{path}`): removes the instance and every descendant and purges their mailboxes.
    /// False when the instance did not exist.
    pub async fn delete_actor(&self, address: &ActorAddress) -> ClientResult<bool> {
        let answer = self.call(Method::DELETE, self.url(&http_path(address)?, &[])?, None).await?;
        match answer.status {
            StatusCode::NO_CONTENT => Ok(true),
            StatusCode::NOT_FOUND => answer.absent::<()>(problem_types::NO_SUCH_INSTANCE).map(|_| false),
            _ => Err(answer.failure()),
        }
    }

    /// Deletes `r`; see [`Self::delete_actor`].
    pub async fn delete<R: ActorRef>(&self, r: &R) -> ClientResult<bool> {
        self.delete_actor(&address_of(r)?).await
    }

    /// Instance URIs that pass `filter` (`GET /actors?prefix=&label=&paused=`), one page at a time; pass
    /// [`PageView::next`] as `cursor` for the following page. A prefix converts into a filter without labels, so
    /// `list_actors("runs.", None, None)` lists by prefix alone; [`ActorFilter::label`] adds labels, each sent as
    /// `label=name=value`, and the server refuses a bad one (`400`). [`ActorFilter::paused`] lists the paused actors
    /// alone, or the others. An answer without the header that says the filter was applied is a [`ClientError::Body`]:
    /// a server before 0.34.0 ignores labels and one before 0.42.0 ignores `paused`, and would list every actor under
    /// the prefix, so upgrade every server before a client filters.
    pub async fn list_actors(
        &self,
        filter: impl Into<ActorFilter>,
        cursor: Option<&str>,
        limit: Option<usize>,
    ) -> ClientResult<PageView<ActorAddress>> {
        let filter = filter.into();
        let query = actor_listing(&filter, cursor, limit);
        filtered(&filter, self.call(Method::GET, self.url("/actors", &query)?, None).await?)
    }

    /// The instances [`Self::list_actors`] pages, with its filter, each with the view [`Self::get_actor`] returns
    /// (`GET /actors/states?prefix=&label=&paused=`; ADR 0033), one page at a time; pass [`PageView::next`] as `cursor`
    /// for the following page. A page is one read of the store; there is no snapshot across pages. Large states make
    /// large pages: pick a smaller `limit` for them. A server before 0.16.9 has no such route and answers with an
    /// error; this method does not fall back to reading each actor.
    pub async fn list_actors_with_state(
        &self,
        filter: impl Into<ActorFilter>,
        cursor: Option<&str>,
        limit: Option<usize>,
    ) -> ClientResult<PageView<ActorView>> {
        let filter = filter.into();
        let query = actor_listing(&filter, cursor, limit);
        filtered(&filter, self.call(Method::GET, self.url("/actors/states", &query)?, None).await?)
    }

    // ---- messages ----

    /// Sends `msg` to `to`, due now; the compiler checks that `to` accepts `msg`. See [`Self::send_message`].
    pub async fn send<R: ActorRef>(&self, to: &R, msg: impl Into<R::Message>) -> ClientResult<SendReceipt> {
        self.send_with(to, msg, SendOptions::default()).await
    }

    /// Sends `msg` to `to` with `options` (delivery time, id, correlation id, headers, retry and retention policies).
    /// See [`Self::send_message`].
    pub async fn send_with<R: ActorRef>(
        &self,
        to: &R,
        msg: impl Into<R::Message>,
        options: SendOptions,
    ) -> ClientResult<SendReceipt> {
        let encoded = message::encode(&msg.into()).map_err(|e| ClientError::Invalid(e.to_string()))?;
        self.send_message(&address_of(to)?, &encoded.message_type, encoded.payload, options).await
    }

    /// Sends a message given as type name and JSON payload (`POST /actors/{path}/messages`), for callers without the
    /// message types. Retried with the same id on transport errors and `503` (see the crate documentation); the
    /// policies of `options` are ignored when the id was already accepted. Errors: `404 no-such-type` when no
    /// registered type matches `to`, `404 no-such-instance` when its type is registered, has no first state
    /// ([`Actor::create_on_send`](cicada::Actor::create_on_send)) and the instance does not exist, `422` for an unknown
    /// type name, a payload that does not match the registered schema of its message type, or (on a node hosting the
    /// type) a payload that cannot be decoded, `409` when the id was accepted for another message, `400` for an invalid
    /// envelope.
    pub async fn send_message(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
    ) -> ClientResult<SendReceipt> {
        let answer = self.send_answer(to, message_type, payload, options).await?;
        match answer.status {
            StatusCode::ACCEPTED => receipt(&answer, false),
            StatusCode::OK => receipt(&answer, true),
            _ => Err(answer.failure()),
        }
    }

    /// The answer of a send, retried with the same id on transport errors and `503` up to [`Self::send_attempts`]: the
    /// last answer, whatever its status, or the last transport error.
    async fn send_answer(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
    ) -> ClientResult<Answer> {
        let request = SendRequest {
            id: Some(options.id.unwrap_or_else(MessageId::random)),
            correlation_id: options.correlation_id,
            headers: options.headers,
            retry: options.retry,
            retention: options.retention,
            ..SendRequest::new(message_type, payload)
        }
        .with_delivery(options.delivery);
        let body = encode(&request)?;
        let url = self.url(&send_path(to)?, &[])?;
        let mut wait = self.retry_delay;
        for attempt in 1..=self.send_attempts {
            let last = attempt == self.send_attempts;
            match self.call(Method::POST, url.clone(), Some(body.clone())).await {
                Err(ClientError::Http(e)) if !last && unavailable_transport(&e) => {}
                Err(e) => return Err(e),
                Ok(answer) if answer.status == StatusCode::SERVICE_UNAVAILABLE && !last => {}
                Ok(answer) => return Ok(answer),
            }
            tokio::time::sleep(wait).await;
            wait = wait.saturating_mul(2);
        }
        unreachable!("the last attempt returns")
    }

    /// The direct children of `address` in address order (`GET /actors/{path}/children`): the actors its turns created
    /// as children. `None` when the instance does not exist. A client walks a tree level by level.
    pub async fn children(
        &self,
        address: &ActorAddress,
        cursor: Option<&str>,
        limit: Option<usize>,
    ) -> ClientResult<Option<PageView<ActorAddress>>> {
        let url = self.url(&format!("/actors/{address}/children"), &listing("", None, cursor, limit))?;
        let answer = self.call(Method::GET, url, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_INSTANCE),
            _ => Err(answer.failure()),
        }
    }

    /// The mailbox of `address` in delivery order (`GET /actors/{path}/mailbox`), each message marked running or
    /// pending, or `None` when the instance does not exist. Pages are not a snapshot: a message retried between two
    /// pages can appear on both; deduplicate by id.
    pub async fn mailbox(
        &self,
        address: &ActorAddress,
        cursor: Option<&str>,
        limit: Option<usize>,
    ) -> ClientResult<Option<PageView<MailboxMessageView>>> {
        let url = self.url(&mailbox_path(address)?, &listing("", None, cursor, limit))?;
        let answer = self.call(Method::GET, url, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_INSTANCE),
            _ => Err(answer.failure()),
        }
    }

    /// Replaces the state of `address` (`PUT /actors/{path}/state`), to repair one that its type no longer decodes, and
    /// returns the actor as it is then, or `None` when it does not exist. The mailbox, children, labels, pin and pause
    /// stay. `expected_version` is the `version` of the actor as you read it.
    ///
    /// Nothing is written when the server refuses: a [`ClientError::Api`] with the problem type
    /// [`TURN_RUNNING`](problem_types::TURN_RUNNING) while a turn runs,
    /// [`STATE_VERSION_CHANGED`](problem_types::STATE_VERSION_CHANGED) when the actor has another version by now, and
    /// [`INVALID_STATE`](problem_types::INVALID_STATE) for a state that does not match the schema of the type. So pause
    /// a busy actor first, wait until its turn ended, and read it again. The schema does not know what a state means: a
    /// changed journal of a flow can match and still break the run.
    pub async fn replace_state(
        &self,
        address: &ActorAddress,
        state: Value,
        expected_version: i64,
    ) -> ClientResult<Option<ActorView>> {
        let url = self.url(&format!("{}/state", http_path(address)?), &[])?;
        let body = encode(&ReplaceStateRequest { state, expected_version })?;
        actor_view(&self.call(Method::PUT, url, Some(body)).await?)
    }

    /// Pauses the mailbox of `address` (`POST /actors/{path}/mailbox/pause`). False when the instance does not exist.
    pub async fn pause_mailbox(&self, address: &ActorAddress) -> ClientResult<bool> {
        self.mailbox_action(address, "pause").await
    }

    /// Resumes the mailbox of `address` (`POST /actors/{path}/mailbox/resume`). False when the instance does not exist.
    pub async fn resume_mailbox(&self, address: &ActorAddress) -> ClientResult<bool> {
        self.mailbox_action(address, "resume").await
    }

    async fn mailbox_action(&self, address: &ActorAddress, action: &str) -> ClientResult<bool> {
        let url = self.url(&format!("{}/mailbox/{action}", http_path(address)?), &[])?;
        let answer = self.call(Method::POST, url, None).await?;
        match answer.status {
            StatusCode::NO_CONTENT => Ok(true),
            StatusCode::NOT_FOUND => answer.absent::<()>(problem_types::NO_SUCH_INSTANCE).map(|_| false),
            _ => Err(answer.failure()),
        }
    }

    /// Gives outcome `purged` to every pending message of `address` except one being handled
    /// (`POST /actors/{path}/mailbox/purge`); returns how many, or `None` when the instance does not exist.
    pub async fn purge_mailbox(&self, address: &ActorAddress) -> ClientResult<Option<u64>> {
        let url = self.url(&format!("{}/mailbox/purge", http_path(address)?), &[])?;
        let answer = self.call(Method::POST, url, None).await?;
        match answer.status {
            StatusCode::OK => Ok(Some(answer.decode::<PurgeResponse>()?.purged)),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_INSTANCE),
            _ => Err(answer.failure()),
        }
    }

    /// The pending messages that `filter` takes (`GET /messages`): instance by instance in URI order, each mailbox in
    /// delivery order, or with [`overdue`](MessageFilter::overdue) the longest overdue first. A prefix converts into a
    /// filter, so `list_pending("order/", None, None)` lists by prefix alone. Pages are not a snapshot; deduplicate by
    /// id. With a message type, or with `overdue` and a correlation id, a page may hold fewer messages than `limit`, or
    /// none, while it has a `next`.
    ///
    /// A server older than 0.42.0 knows only the prefix. An answer that shows it is a [`ClientError::Body`]: a message of
    /// another type or correlation id, and for `overdue` two messages of one actor, or not the longest overdue first.
    pub async fn list_pending(
        &self,
        filter: impl Into<MessageFilter>,
        cursor: Option<&str>,
        limit: Option<usize>,
    ) -> ClientResult<PageView<MessageView>> {
        let filter = filter.into();
        let mut query = listing(&filter.prefix, None, cursor, limit);
        push(&mut query, "messageType", &filter.message_type);
        push(&mut query, "correlationId", &filter.correlation_id);
        if filter.overdue {
            query.push(("overdue", "true".to_owned()));
        }
        let page: PageView<MessageView> = self.call(Method::GET, self.url("/messages", &query)?, None).await?.ok()?;
        let taken = |message: &MessageView| {
            is_or_any(&filter.message_type, Some(&message.message_type))
                && is_or_any(&filter.correlation_id, message.correlation_id.as_ref())
        };
        match page.items.iter().all(taken) && (!filter.overdue || is_overdue(&page.items)) {
            true => Ok(page),
            false => Err(ignored_filter("messages")),
        }
    }

    /// Status of message `id` (`GET /messages/{id}`), or `None` when unknown or past retention.
    pub async fn status(&self, id: &MessageId) -> ClientResult<Option<MessageStatusView>> {
        let answer = self.call(Method::GET, self.url(&message_path(id)?, &[])?, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_MESSAGE),
            _ => Err(answer.failure()),
        }
    }

    /// Sends `msg` to `to`, due now, and waits until it has ended: [`Self::send`], then [`Self::wait_outcome`]. A
    /// failed message is an `Ok` too, with its reason in [`OutcomeView::error`].
    ///
    /// `timeout` covers the send and the wait. When it passes, this is [`ActorApiError::TimedOut`]: the message may still
    /// be accepted and may still run, so calling this again would send a second one. The text names the message's id. To
    /// wait on, or to repeat a send without a second message, use [`Self::send_with`] with an id of your own
    /// ([`SendOptions::id`]) and then [`Self::wait_outcome`].
    ///
    /// A send that is refused is an error, such as [`ActorApiError::NoSuchInstance`]. The send is tried
    /// [`Self::send_attempts`] times with the same id after a transport error or a `503`. When it still fails, and at once
    /// for a `408`, `429`, `502` or `504`, this is [`ActorApiError::Unavailable`], also long before the time is up: the
    /// message may have been accepted, and the text names its id.
    pub async fn send_and_wait<R: ActorRef>(
        &self,
        to: &R,
        msg: impl Into<R::Message>,
        timeout: Duration,
    ) -> Result<OutcomeView, ActorApiError> {
        let wait = Wait::new(timeout);
        let id = wait.send(self, to, msg).await?;
        self.outcome_within(wait, &id).await?.ok_or_else(|| wait::no_record(&id))
    }

    /// Waits until the message `id` has ended and returns how, as `ActorSystem::wait_outcome` does on a node: done,
    /// failed with its reason, cancelled or purged. At once when it has ended already. A failed attempt that will be
    /// tried again is no end.
    ///
    /// `None` says that there is no record, so waiting on has no use: the message ended and its record was removed, as
    /// with [`Retention::REMOVE_ON_DONE`](cicada::retention::Retention::REMOVE_ON_DONE), or the id is unknown.
    ///
    /// [`ActorApiError::TimedOut`] when `timeout` passes first; the text says where the message is. The wait only reads
    /// (`GET /messages/{id}`), so nothing changes and a later call waits again. It reads at once, then after 50 ms,
    /// doubles the pause up to 1 s, and reads once more when the time runs out; that read may take a second longer. A
    /// node that is unavailable or cannot be reached is asked again, also at a wrong host or port, and the text of the
    /// timeout then holds that error; every other error ends the wait.
    pub async fn wait_outcome(&self, id: &MessageId, timeout: Duration) -> Result<Option<OutcomeView>, ActorApiError> {
        self.outcome_within(Wait::new(timeout), id).await
    }

    async fn outcome_within(&self, wait: Wait, id: &MessageId) -> Result<Option<OutcomeView>, ActorApiError> {
        let awaited = format!("message {id} had not ended");
        wait.poll(
            awaited,
            || self.read_status(id),
            |view| {
                let Some(view) = view else { return ControlFlow::Break(None) };
                match view.finished_at {
                    Some(finished_at) if view.status.is_finished() => ControlFlow::Break(Some(OutcomeView {
                        id: view.id,
                        actor: view.message.to.clone(),
                        status: view.status,
                        error: view.error,
                        finished_at,
                        retried_by: view.retried_by,
                        dismissed_at: view.dismissed_at,
                        node: view.node,
                        started_at: view.started_at,
                        message: view.message,
                    })),
                    _ => {
                        let running = view.status == MessageState::Running;
                        ControlFlow::Continue(wait::unfinished(running, view.last_error.as_deref()))
                    }
                }
            },
        )
        .await
    }

    /// The messages sent by the turn that handled `id`, one level down (`GET /messages/{id}/caused`): pending ones and
    /// retained outcomes, in message-id order. `None` when `id` is unknown or past retention. Pages are not a snapshot.
    pub async fn caused_by(
        &self,
        id: &MessageId,
        cursor: Option<&str>,
        limit: Option<usize>,
    ) -> ClientResult<Option<PageView<MessageStatusView>>> {
        let url = self.url(&format!("{}/caused", message_path(id)?), &listing("", None, cursor, limit))?;
        let answer = self.call(Method::GET, url, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_MESSAGE),
            _ => Err(answer.failure()),
        }
    }

    /// Admin cancel of a pending message (`POST /messages/{id}/cancel`).
    pub async fn cancel(&self, id: &MessageId) -> ClientResult<CancelOutcome> {
        let url = self.url(&format!("{}/cancel", message_path(id)?), &[])?;
        let answer = self.call(Method::POST, url, None).await?;
        match answer.status {
            StatusCode::NO_CONTENT => Ok(CancelOutcome::Cancelled),
            StatusCode::NOT_FOUND => {
                answer.absent::<()>(problem_types::NO_SUCH_MESSAGE).map(|_| CancelOutcome::NotFound)
            }
            StatusCode::CONFLICT => match answer.problem().problem_type.as_str() {
                problem_types::MESSAGE_RUNNING => Ok(CancelOutcome::Running),
                problem_types::MESSAGE_FINISHED => Ok(CancelOutcome::AlreadyFinished),
                _ => Err(answer.failure()),
            },
            _ => Err(answer.failure()),
        }
    }

    /// Sends a failed or cancelled message again as a new message with a new id and else as it was, its sender included
    /// (`POST /messages/{id}/retry`), or `None` when `id` is unknown or past retention. Other refusals are
    /// [`ClientError::Api`]: `404 no-such-instance` when the target is gone and its type has no first state
    /// ([`Actor::create_on_send`](cicada::Actor::create_on_send); with one, the retry creates the target),
    /// `409 message-not-retryable` for a pending, running, done or purged message, and for one whose payload is nested
    /// deeper than 64 levels (stored before 0.16.0, or a `Failed` about a payload at the limit).
    pub async fn retry(&self, id: &MessageId) -> ClientResult<Option<SendReceipt>> {
        let url = self.url(&format!("{}/retry", message_path(id)?), &[])?;
        let answer = self.call(Method::POST, url, None).await?;
        match answer.status {
            StatusCode::ACCEPTED => Ok(Some(receipt(&answer, false)?)),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_MESSAGE),
            _ => Err(answer.failure()),
        }
    }

    /// Makes a pending message due now, at a new place in delivery order (`POST /messages/{id}/deliver-now`), or `None`
    /// when `id` is unknown or past retention. A running or finished message is `409` as [`ClientError::Api`].
    pub async fn deliver_now(&self, id: &MessageId) -> ClientResult<Option<MessageView>> {
        let url = self.url(&format!("{}/deliver-now", message_path(id)?), &[])?;
        let answer = self.call(Method::POST, url, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_MESSAGE),
            _ => Err(answer.failure()),
        }
    }

    /// Pauses actors by addresses or filter, at most 1000 per call, in one transaction (`POST /actors/bulk-pause`). Ones
    /// that are paused already or do not exist are skipped: call again while [`BulkResponse::more`]. It holds the actors
    /// that exist now; [`Self::pause_type`] also holds those that are created later.
    pub async fn bulk_pause_actors(&self, request: &BulkActorsRequest) -> ClientResult<BulkResponse> {
        let url = self.url("/actors/bulk-pause", &[])?;
        self.call(Method::POST, url, Some(encode(request)?)).await?.ok()
    }

    /// Resumes paused actors by addresses or filter, at most 1000 per call, in one transaction (`POST
    /// /actors/bulk-resume`): call again while [`BulkResponse::more`].
    pub async fn bulk_resume_actors(&self, request: &BulkActorsRequest) -> ClientResult<BulkResponse> {
        let url = self.url("/actors/bulk-resume", &[])?;
        self.call(Method::POST, url, Some(encode(request)?)).await?.ok()
    }

    /// Deletes actors by addresses or filter, each with every descendant, at most 1000 per call and for at most 5
    /// seconds (`POST /actors/bulk-delete`): call again while [`BulkResponse::more`]. A descendant that went with its
    /// ancestor is not counted. Each actor is a transaction of its own, so a call that fails half way keeps what it did,
    /// and the detail of the problem names the actor at which it stopped and how many went.
    /// [`Self::list_actors`] with the same prefix and labels lists what goes.
    ///
    /// ```no_run
    /// # async fn example(actors: cicada_client::ActorClient) -> Result<(), cicada_client::ClientError> {
    /// use cicada::api::BulkActorsRequest;
    ///
    /// let test_tenant = BulkActorsRequest::prefix("order/").label("tenant", "test-7");
    /// while actors.bulk_delete_actors(&test_tenant).await?.more {}
    /// # Ok(()) }
    /// ```
    pub async fn bulk_delete_actors(&self, request: &BulkActorsRequest) -> ClientResult<BulkResponse> {
        let url = self.url("/actors/bulk-delete", &[])?;
        self.call(Method::POST, url, Some(encode(request)?)).await?.ok()
    }

    /// Cancels messages by ids or filter, at most 1000 per call (`POST /messages/bulk-cancel`).
    pub async fn bulk_cancel(&self, request: &BulkRequest) -> ClientResult<BulkResponse> {
        let url = self.url("/messages/bulk-cancel", &[])?;
        self.call(Method::POST, url, Some(encode(request)?)).await?.ok()
    }

    /// Retries messages by ids or filter, at most 1000 per call (`POST /messages/bulk-retry`), and by filter for at
    /// most 5 seconds: call again while [`BulkResponse::more`]. A filter takes the open failures only:
    /// [`Self::outcomes`] with the same filters, the status `failed` and `handled(false)` lists them.
    pub async fn bulk_retry(&self, request: &BulkFailuresRequest) -> ClientResult<BulkResponse> {
        let url = self.url("/messages/bulk-retry", &[])?;
        self.call(Method::POST, url, Some(encode(request)?)).await?.ok()
    }

    /// Marks failures as seen, for those that nobody will retry, by ids or filter, at most 1000 per call (`POST
    /// /messages/bulk-dismiss`). It deletes nothing, and a dismissed message can still be retried by its id.
    pub async fn bulk_dismiss(&self, request: &BulkFailuresRequest) -> ClientResult<BulkResponse> {
        let url = self.url("/messages/bulk-dismiss", &[])?;
        self.call(Method::POST, url, Some(encode(request)?)).await?.ok()
    }

    /// Finished messages with envelope and error (`GET /outcomes`): one page of those `query` takes, the oldest first
    /// unless it says [`newest_first`](OutcomesQuery::newest_first). A query with an address and a prefix is a `400`.
    ///
    /// With a filter that has no index a page may hold fewer outcomes than its limit, or none, while it has a `next`:
    /// read on until `next` is `None`. [`OutcomesQuery`] names those filters.
    ///
    /// A server older than 0.41.0 knows no order and no address: it answers the oldest first, and an outcome of another
    /// actor than the one asked for is a [`ClientError::Body`]. One older than 0.42.0 ignores the filters `until`,
    /// `handled`, message type, correlation id, error and node. An answer with an outcome that one of them leaves out is a
    /// [`ClientError::Body`] too, and so is one without the marks that `handled` asks for.
    ///
    /// ```no_run
    /// # async fn example(client: cicada_client::ActorClient) -> Result<(), Box<dyn std::error::Error>> {
    /// use cicada::{ActorAddress, OutcomesQuery};
    ///
    /// let last_ten = OutcomesQuery::new().address(&ActorAddress::parse("order/7")?).newest_first().limit(10);
    /// let page = client.outcomes(&last_ten).await?;
    /// if let Some(next) = page.next {
    ///     let ten_before = client.outcomes(&last_ten.after(next)).await?;
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn outcomes(&self, query: &OutcomesQuery) -> ClientResult<PageView<OutcomeView>> {
        let cursor = query.cursor.as_ref().map(|cursor| cursor.0.as_str());
        let mut params = listing(&query.prefix, query.since, cursor, query.limit);
        if let Some(address) = &query.address {
            params.push(("address", address.to_string()));
        }
        if let Some(status) = query.status {
            params.push(("status", status.wire_name().to_owned()));
        }
        if query.newest_first {
            params.push(("order", "desc".to_owned()));
        }
        push(&mut params, "until", &query.until.map(format_instant));
        push(&mut params, "handled", &query.handled);
        push(&mut params, "messageType", &query.message_type);
        push(&mut params, "correlationId", &query.correlation_id);
        push(&mut params, "errorContains", &query.error_contains);
        push(&mut params, "node", &query.node);
        let answer = self.call(Method::GET, self.url("/outcomes", &params)?, None).await?;
        let page: PageView<OutcomeView> = answer.ok()?;
        // Without the key an outcome reads as one that nobody handled.
        let has_marks = query.handled.is_none() || answer.decode::<PageView<Marked>>().is_ok();
        let taken = |outcome: &OutcomeView| {
            query.until.is_none_or(|until| outcome.finished_at < until)
                && query
                    .handled
                    .is_none_or(|handled| handled == (outcome.retried_by.is_some() || outcome.dismissed_at.is_some()))
                && is_or_any(&query.message_type, Some(&outcome.message.message_type))
                && is_or_any(&query.correlation_id, outcome.message.correlation_id.as_ref())
                && is_or_any(&query.node.as_ref().map(NodeId::to_string), outcome.node.as_ref())
                && query
                    .error_contains
                    .as_ref()
                    .is_none_or(|text| outcome.error.as_ref().is_some_and(|error| error.contains(text)))
        };
        match &query.address {
            Some(address) if page.items.iter().any(|outcome| outcome.actor != *address) => {
                Err(ClientError::Body(format!(
                    "the server ignored the address {address} and answered outcomes of other actors; upgrade it to \
                     0.41.0 or later"
                )))
            }
            _ if !has_marks || !page.items.iter().all(taken) => Err(ignored_filter("outcomes")),
            _ => Ok(page),
        }
    }

    /// The number of actors, running turns, pending messages and visible failed outcomes under the URI `prefix` (empty:
    /// all), and the delivery time of the oldest due message, in total and per type (`GET /stats`). It costs the server
    /// a read of every row under the prefix. A server before 0.42.0 does not count per type: its answer is a
    /// [`ClientError::Body`].
    pub async fn stats(&self, prefix: &str) -> ClientResult<StatsView> {
        let query = listing(prefix, None, None, None);
        self.call(Method::GET, self.url("/stats", &query)?, None).await?.ok()
    }

    // ---- nodes and turns ----

    /// The node that answers (`GET /node`): its version, the operations it serves, its settings and what the caller's
    /// token may do. It answers during a store outage too. A server older than 0.42.0 answers `404`, an error.
    pub async fn serving_node(&self) -> ClientResult<ServingNodeView> {
        self.call(Method::GET, self.url("/node", &[])?, None).await?.ok()
    }

    /// Every node with its status and the number of its running turns (`GET /nodes`).
    pub async fn nodes(&self) -> ClientResult<Vec<NodeView>> {
        let list: NodeListView = self.call(Method::GET, self.url("/nodes", &[])?, None).await?.ok()?;
        Ok(list.items)
    }

    /// Every worker seen in lease requests, with its status, what it says about itself and the number of its running
    /// turns (`GET /workers`, ADR 0084). Display only. A server older than 0.28.1 answers `404`, an error.
    pub async fn workers(&self) -> ClientResult<Vec<WorkerView>> {
        let list: WorkerListView = self.call(Method::GET, self.url("/workers", &[])?, None).await?.ok()?;
        Ok(list.items)
    }

    /// One worker with its status, what it says about itself and its running turns (`GET /workers/{worker}`), or `None`;
    /// its row goes a day after it was last seen. An id of `.` or `..` is as for [`Self::node`]. A server older than
    /// 0.42.0 answers `404`, an error.
    pub async fn worker(&self, id: &NodeId) -> ClientResult<Option<WorkerDetailView>> {
        check_segment(id.as_str(), &format_args!("Worker id {id}"))?;
        let url = self.url(&format!("/workers/{}", percent::encode(id.as_str())), &[])?;
        let answer = self.call(Method::GET, url, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_WORKER),
            _ => Err(answer.failure()),
        }
    }

    /// One node with its status and running turns (`GET /nodes/{node}`), or `None`.
    /// For `.` and `..`, URL parsing would remove the segment, so this returns [`ClientError::Invalid`]
    /// without sending a request.
    pub async fn node(&self, id: &NodeId) -> ClientResult<Option<NodeDetailView>> {
        check_segment(id.as_str(), &format_args!("Node id {id}"))?;
        let url = self.url(&format!("/nodes/{}", percent::encode(id.as_str())), &[])?;
        let answer = self.call(Method::GET, url, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_NODE),
            _ => Err(answer.failure()),
        }
    }

    /// The turns running now, optionally of one `node` and under a URI `prefix` (`GET /turns`).
    pub async fn turns(
        &self,
        node: Option<&NodeId>,
        prefix: &str,
        cursor: Option<&str>,
        limit: Option<usize>,
    ) -> ClientResult<PageView<RunningTurnView>> {
        let mut query = listing(prefix, None, cursor, limit);
        if let Some(node) = node {
            query.push(("node", node.to_string()));
        }
        self.call(Method::GET, self.url("/turns", &query)?, None).await?.ok()
    }

    /// The turn running now on `address` (`GET /actors/{path}/turn`), or `None`.
    pub async fn turn(&self, address: &ActorAddress) -> ClientResult<Option<RunningTurnView>> {
        let answer = self.call(Method::GET, self.url(&turn_path(address)?, &[])?, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_RUNNING_TURN),
            _ => Err(answer.failure()),
        }
    }

    /// Asks the owning node to cancel the running turn of `address` (`POST /actors/{path}/turn/cancel`); it stops within
    /// one heartbeat. False when no turn is running.
    pub async fn cancel_turn(&self, address: &ActorAddress) -> ClientResult<bool> {
        let url = self.url(&format!("{}/cancel", turn_path(address)?), &[])?;
        let answer = self.call(Method::POST, url, None).await?;
        match answer.status {
            StatusCode::ACCEPTED => Ok(true),
            StatusCode::NOT_FOUND => answer.absent::<()>(problem_types::NO_RUNNING_TURN).map(|_| false),
            _ => Err(answer.failure()),
        }
    }

    // ---- types and health ----

    /// All registered types with their JSON Schemas and whether they are paused (`GET /types`).
    pub async fn types(&self) -> ClientResult<Vec<TypeView>> {
        let list: TypeListView = self.call(Method::GET, self.url("/types", &[])?, None).await?.ok()?;
        Ok(list.items)
    }

    /// One registered type with its JSON Schemas and whether it is paused (`GET /types/{name}`), or `None`.
    pub async fn get_type(&self, name: &TypeName) -> ClientResult<Option<TypeView>> {
        let answer = self.call(Method::GET, self.url(&format!("/types/{name}"), &[])?, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_TYPE),
            _ => Err(answer.failure()),
        }
    }

    /// Registers `contract` without hosting its type (`PUT /types/{name}`), so that the server accepts creates and sends
    /// before a worker runs it; returns the stored type. Only the schemas and the versions are sent, the versions only
    /// when they are not 1 and 0, so a contract at the defaults registers on a server before 0.34.0 too: the server
    /// computes the hash, also for a contract read from a registry entry. An equal hash answers the stored type with its
    /// first descriptions; a higher version or base version, and none lower, replaces the registration and answers
    /// the new type (ADR 0100). Errors: `409 contract-conflict` when the name is registered with a different hash that
    /// this contract does not replace, `422 invalid-contract` for a schema that is not an object or a boolean, nested
    /// deeper than 120 levels or with a NUL character, or a message name beyond the send limits, and `400` for a
    /// version out of bounds; nothing is replaced.
    pub async fn register_type(&self, contract: &Contract) -> ClientResult<TypeView> {
        let body = encode(&register_request(contract))?;
        let url = self.url(&format!("/types/{}", contract.type_name()), &[])?;
        self.call(Method::PUT, url, Some(body)).await?.ok()
    }

    /// Removes the registration of the type `name` (`DELETE /types/{name}`): [`RemoveTypeResult::Removed`] (`204`),
    /// [`RemoveTypeResult::Absent`] (`404`) or [`RemoveTypeResult::InUse`] while actors of the type exist (`409`). A
    /// node that still hosts the type registers it again at its next start.
    pub async fn remove_type(&self, name: &TypeName) -> ClientResult<RemoveTypeResult> {
        let answer = self.call(Method::DELETE, self.url(&format!("/types/{name}"), &[])?, None).await?;
        match answer.status {
            StatusCode::NO_CONTENT => Ok(RemoveTypeResult::Removed),
            StatusCode::NOT_FOUND => answer.absent::<()>(problem_types::NO_SUCH_TYPE).map(|_| RemoveTypeResult::Absent),
            StatusCode::CONFLICT if answer.problem().problem_type == problem_types::TYPE_IN_USE => {
                Ok(RemoveTypeResult::InUse)
            }
            _ => Err(answer.failure()),
        }
    }

    /// Pauses the type `name` (`POST /types/{name}/pause`): no new turn starts on any actor of it, also not on one created
    /// later. Messages queue up and running turns finish. False when the type is not registered.
    ///
    /// Once it returns, no turn of the type starts. A [`ClientError::Api`] with the problem type
    /// [`CLAIM_UNDER_WAY`](problem_types::CLAIM_UNDER_WAY) says that the type is paused too, but that a claim from before
    /// the pause hangs, whose turn may still start: pause it again to wait again.
    pub async fn pause_type(&self, name: &TypeName) -> ClientResult<bool> {
        self.type_action(name, "pause").await
    }

    /// Resumes the type `name` (`POST /types/{name}/resume`). An actor that was paused by itself stays paused. False when
    /// the type is not registered.
    pub async fn resume_type(&self, name: &TypeName) -> ClientResult<bool> {
        self.type_action(name, "resume").await
    }

    async fn type_action(&self, name: &TypeName, action: &str) -> ClientResult<bool> {
        let answer = self.call(Method::POST, self.url(&format!("/types/{name}/{action}"), &[])?, None).await?;
        match answer.status {
            StatusCode::NO_CONTENT => Ok(true),
            StatusCode::NOT_FOUND => answer.absent::<()>(problem_types::NO_SUCH_TYPE).map(|_| false),
            _ => Err(answer.failure()),
        }
    }

    /// True when the node is up and its store reachable (`GET /health` answers `200`); false on `503`.
    pub async fn health(&self) -> ClientResult<bool> {
        let answer = self.call(Method::GET, self.url("/health", &[])?, None).await?;
        match answer.status {
            StatusCode::OK => Ok(true),
            StatusCode::SERVICE_UNAVAILABLE => Ok(false),
            _ => Err(answer.failure()),
        }
    }

    // ---- watches ----

    /// The stored watches in the order of target and watcher (`GET /watches`): of one `watcher`, of exactly one stored
    /// `target` (not every target that would match an actor), of both, or all; pass [`PageView::next`] as `cursor` for
    /// the following page.
    pub async fn watches(
        &self,
        watcher: Option<&ActorAddress>,
        target: Option<&WatchTarget>,
        cursor: Option<&str>,
        limit: Option<usize>,
    ) -> ClientResult<PageView<WatchView>> {
        let mut query = listing("", None, cursor, limit);
        query.extend(watcher.map(|w| ("watcher", w.to_string())));
        query.extend(target.map(|t| ("target", t.to_string())));
        self.call(Method::GET, self.url("/watches", &query)?, None).await?.ok()
    }

    /// Sets the watch of `watcher` on `target` (`PUT /watches`); true when it is new, false when it was set already.
    /// Errors: `404 no-such-type` when no registered type matches the watcher, `404 no-such-instance` when the watcher
    /// does not exist, `422 not-a-watcher` when its type does not declare the messages `Failed` and `Stopped`.
    pub async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> ClientResult<bool> {
        let body = encode(&WatchRequest { target: target.clone(), watcher: watcher.clone() })?;
        let answer = self.call(Method::PUT, self.url("/watches", &[])?, Some(body)).await?;
        match answer.status {
            StatusCode::CREATED => Ok(true),
            StatusCode::OK => Ok(false),
            _ => Err(answer.failure()),
        }
    }

    /// Removes the watch of `watcher` on `target` (`DELETE /watches`); false when it was not stored.
    pub async fn unwatch(&self, target: &WatchTarget, watcher: &ActorAddress) -> ClientResult<bool> {
        let query = [("target", target.to_string()), ("watcher", watcher.to_string())];
        let answer = self.call(Method::DELETE, self.url("/watches", &query)?, None).await?;
        match answer.status {
            StatusCode::NO_CONTENT => Ok(true),
            StatusCode::NOT_FOUND => answer.absent::<()>(problem_types::NO_SUCH_WATCH).map(|_| false),
            _ => Err(answer.failure()),
        }
    }

    // ---- plumbing ----

    fn url(&self, path: &str, query: &[(&str, String)]) -> ClientResult<Url> {
        let mut url = Url::parse(&format!("{}{path}", self.base))
            .map_err(|e| ClientError::Invalid(format!("Invalid API URL: {e}")))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    async fn call(&self, method: Method, url: Url, body: Option<String>) -> ClientResult<Answer> {
        let mut request = self.http.request(method, url);
        if let Some(body) = body {
            request = request.header(reqwest::header::CONTENT_TYPE, "application/json").body(body);
        }
        let response = request.send().await?;
        let status = response.status();
        let applied = |header| {
            let value = response.headers().get(header);
            value.is_some_and(|v| v.as_bytes() == cicada::api::LABEL_FILTER_APPLIED.as_bytes())
        };
        let applied = AppliedFilters {
            labels: applied(cicada::api::LABEL_FILTER_HEADER),
            paused: applied(cicada::api::PAUSED_FILTER_HEADER),
        };
        let body = response.bytes().await?;
        // Not `response.text()`: it puts U+FFFD for what is not UTF-8, and the state read would not be the one stored.
        let text = match std::str::from_utf8(&body) {
            Ok(text) => text.to_owned(),
            Err(e) if status.is_success() => {
                return Err(ClientError::Body(format!("the answer is not UTF-8: {e}")));
            }
            Err(_) => String::from_utf8_lossy(&body).into_owned(),
        };
        Ok(Answer { status, text, applied })
    }
}

/// A status worth asking again: the node, or a proxy in front of it, cannot answer now (`408`, `429`, `502`, `503`,
/// `504`). The one "unavailable" rule of the crate, with [`unavailable_transport`].
pub(crate) fn unavailable_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 502 | 503 | 504)
}

/// A transport failure worth asking again: any but a request this client cannot build.
pub(crate) fn unavailable_transport(e: &reqwest::Error) -> bool {
    !e.is_builder()
}

/// The answer of `GET /actors/{path}`: the view, or `None` for the API's own `404`.
fn actor_view(answer: &Answer) -> ClientResult<Option<ActorView>> {
    match answer.status {
        StatusCode::OK => answer.decode().map(Some),
        StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_INSTANCE),
        _ => Err(answer.failure()),
    }
}

fn decode_state<S: DeserializeOwned>(view: ActorView) -> ClientResult<S> {
    serde_json::from_value(view.state)
        .map_err(|e| ClientError::Body(format!("The state of {} cannot be decoded: {e}", view.address)))
}

fn receipt(answer: &Answer, duplicate: bool) -> ClientResult<SendReceipt> {
    let response: SendResponse = answer.decode()?;
    Ok(SendReceipt { id: response.id, deliver_at: response.deliver_at, duplicate })
}

fn encode<T: Serialize>(value: &T) -> ClientResult<String> {
    serde_json::to_string(value).map_err(|e| ClientError::Invalid(format!("The request cannot be encoded: {e}")))
}

fn address_of<R: ActorRef>(r: &R) -> ClientResult<ActorAddress> {
    r.address().map_err(|e| ClientError::Invalid(e.to_string()))
}

/// The query of a listing.
fn listing(
    prefix: &str,
    since: Option<Timestamp>,
    cursor: Option<&str>,
    limit: Option<usize>,
) -> Vec<(&'static str, String)> {
    let mut query = Vec::new();
    if !prefix.is_empty() {
        query.push(("prefix", prefix.to_owned()));
    }
    if let Some(since) = since {
        query.push(("since", format_instant(since)));
    }
    if let Some(cursor) = cursor {
        query.push(("cursor", cursor.to_owned()));
    }
    if let Some(limit) = limit {
        query.push(("limit", limit.to_string()));
    }
    query
}

/// Adds the parameter `name` when there is a value.
fn push(query: &mut Vec<(&'static str, String)>, name: &'static str, value: &Option<impl ToString>) {
    query.extend(value.as_ref().map(|value| (name, value.to_string())));
}

/// True when there is no `filter`, or `value` is what it asks for.
fn is_or_any(filter: &Option<String>, value: Option<&String>) -> bool {
    filter.is_none() || filter.as_ref() == value
}

/// An outcome of a server that writes the marks: always with the key, null for none.
#[derive(serde::Deserialize)]
struct Marked {
    #[serde(rename = "retriedBy")]
    _retried_by: serde::de::IgnoredAny,
}

/// Whether `messages` can be a page of overdue ones: one of each actor, by its time and then by the actor.
fn is_overdue(messages: &[MessageView]) -> bool {
    let actors: std::collections::HashSet<_> = messages.iter().map(|m| m.to.as_str()).collect();
    actors.len() == messages.len() && messages.is_sorted_by_key(|m| (m.deliver_at, m.to.as_str()))
}

/// A page with an item that its filter leaves out.
fn ignored_filter(what: &str) -> ClientError {
    ClientError::Body(format!(
        "the server ignored a filter and answered {what} that it leaves out; upgrade it to 0.42.0 or later"
    ))
}

/// The query of an actor listing: [`listing`] with one `label=name=value` per label of `filter`.
fn actor_listing(filter: &ActorFilter, cursor: Option<&str>, limit: Option<usize>) -> Vec<(&'static str, String)> {
    let mut query = listing(&filter.prefix, None, cursor, limit);
    query.extend(filter.labels.iter().map(|(name, value)| ("label", format!("{name}={value}"))));
    query.extend(filter.paused.map(|paused| ("paused", paused.to_string())));
    query
}

/// The page of an actor listing's `answer`; an error when `filter` has labels or a pause and the server did not say
/// that it applied them, as a server before 0.34.0 ignores `label` and one before 0.42.0 ignores `paused`.
fn filtered<T: DeserializeOwned>(filter: &ActorFilter, answer: Answer) -> ClientResult<T> {
    let page = answer.ok()?;
    if !filter.labels.is_empty() && !answer.applied.labels {
        return Err(ClientError::Body(format!(
            "the server ignored the label filter (no {}: {} in the answer); upgrade it to 0.34.0 or later",
            cicada::api::LABEL_FILTER_HEADER,
            cicada::api::LABEL_FILTER_APPLIED
        )));
    }
    if filter.paused.is_some() && !answer.applied.paused {
        return Err(ignored_filter("actors"));
    }
    Ok(page)
}

/// Refuses a path segment that URL parsing would remove (`.`, `..`), also escaped.
fn check_segment(segment: &str, what: &dyn std::fmt::Display) -> ClientResult<()> {
    if matches!(segment, "." | "..") {
        return Err(ClientError::Invalid(format!(
            "{what} has the segment '{segment}', which cannot be addressed by URL: URL parsing removes dot segments"
        )));
    }
    Ok(())
}

fn http_path(address: &ActorAddress) -> ClientResult<String> {
    Ok(format!("/actors/{address}"))
}

fn mailbox_path(address: &ActorAddress) -> ClientResult<String> {
    Ok(format!("/actors/{address}/mailbox"))
}

fn send_path(address: &ActorAddress) -> ClientResult<String> {
    Ok(format!("/actors/{address}/messages"))
}

fn turn_path(address: &ActorAddress) -> ClientResult<String> {
    Ok(format!("/actors/{address}/turn"))
}

fn message_path(id: &MessageId) -> ClientResult<String> {
    check_segment(id.as_str(), &format!("Message id {id}"))?;
    Ok(format!("/messages/{}", percent::encode(id.as_str())))
}
