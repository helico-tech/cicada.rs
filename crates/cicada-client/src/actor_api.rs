//! The actor API (ADR 0086) over HTTP: [`ActorCalls`] on [`ActorClient`], and [`HttpActorApi`], [`ActorApi`] for a
//! worker over HTTP (ADR 0088).

use std::collections::BTreeSet;

use async_trait::async_trait;
use cicada::address::TypeName;
use cicada::api::flows::FlowRunView;
use cicada::api::{CreateActorRequest, CreateActorResponse, MessageStatusView, WatchRequest, WatchView, problem_types};
use cicada::runtime::{ActorApi, ActorApiError, ActorCalls, SendReceipt, Worker};
use cicada::store::{MessageId, NodeId};
use cicada::{ActorAddress, CreateOptions, SendOptions, WatchTarget};
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{
    ActorClient, Answer, ClientError, actor_view, encode, http_path, message_path, receipt, unavailable_status,
    unavailable_transport,
};

/// The actor API over HTTP: an [`ActorClient`] with the id and the hosted types of the [`Worker`] it serves, so that
/// `App::on_start` and `App::task` of `cicada-app` run in a worker over HTTP as on a node on the store.
///
/// Its calls, their errors and their retries are those of [`ActorCalls`] on `ActorClient`; code without a worker uses
/// the client itself. [`node_id`](ActorApi::node_id) and [`hosted_types`](ActorApi::hosted_types) are the worker's and
/// make no request; [`store_node`](ActorApi::store_node) is `None`. The `worker` scope of `serve`'s `App::tokens`
/// covers create, send and watch, but not [`read_state`](ActorCalls::read_state), which needs `read`, and
/// [`delete_actor`](ActorCalls::delete_actor), which needs `operator`: they are `Fatal` with the server's `403`.
///
/// ```no_run
/// # async fn example(worker: cicada::runtime::Worker) -> Result<(), Box<dyn std::error::Error>> {
/// use std::sync::Arc;
/// use cicada::ActorApi;
/// use cicada_client::{ActorClient, HttpActorApi};
///
/// // No redirects: a redirect can send a POST again.
/// let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build()?;
/// let client = ActorClient::with_client("https://actors.internal", http);
/// let api: Arc<dyn ActorApi> = Arc::new(HttpActorApi::new(client, &worker));
/// assert!(api.store_node().is_none());
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct HttpActorApi {
    client: ActorClient,
    node_id: NodeId,
    hosted: BTreeSet<TypeName>,
}

impl HttpActorApi {
    /// The actor API of `worker` through `client`: the worker's [`worker_id`](cicada::runtime::WorkerConfig::worker_id)
    /// and hosted types, so that they cannot disagree with the worker.
    pub fn new(client: ActorClient, worker: &Worker) -> Self {
        Self { client, node_id: worker.config().worker_id.clone(), hosted: worker.hosted_types() }
    }
}

/// What a failed answer means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    NoSuchType,
    NoSuchInstance,
    Invalid,
    Unavailable,
    Fatal,
}

/// The kind of an answer with `status` that is not a success of its call: by the status alone, except that a `404`
/// goes by its `problem_type`.
pub(crate) fn kind(status: u16, problem_type: &str) -> Kind {
    match status {
        400 | 409 | 413 | 422 => Kind::Invalid,
        status if unavailable_status(status) => Kind::Unavailable,
        404 if problem_type == problem_types::NO_SUCH_TYPE => Kind::NoSuchType,
        404 if problem_type == problem_types::NO_SUCH_INSTANCE => Kind::NoSuchInstance,
        _ => Kind::Fatal,
    }
}

fn error_of(kind: Kind, why: String) -> ActorApiError {
    match kind {
        Kind::NoSuchType => ActorApiError::NoSuchType(why),
        Kind::NoSuchInstance => ActorApiError::NoSuchInstance(why),
        Kind::Invalid => ActorApiError::Invalid(why),
        Kind::Unavailable => ActorApiError::Unavailable(why),
        Kind::Fatal => ActorApiError::Fatal(why),
    }
}

/// The error of an answer its call does not expect.
fn unexpected(what: &str, answer: &Answer) -> ActorApiError {
    let problem = answer.problem();
    let detail = problem.detail.as_deref().map(|d| format!(": {d}")).unwrap_or_default();
    let why = format!("{what}: HTTP {} {}{detail}", answer.status.as_u16(), problem.title);
    error_of(kind(answer.status.as_u16(), &problem.problem_type), why)
}

/// The error of a call that got no answer it can use.
fn client_error(what: &str, e: ClientError) -> ActorApiError {
    match e {
        ClientError::Invalid(why) => ActorApiError::Invalid(format!("{what}: {why}")),
        ClientError::Http(e) if unavailable_transport(&e) => ActorApiError::Unavailable(format!("{what}: {e}")),
        ClientError::Http(e) => ActorApiError::Invalid(format!("{what}: {e}")),
        e @ (ClientError::Api(_) | ClientError::Body(_)) => ActorApiError::Fatal(format!("{what}: {e}")),
    }
}

/// The body of a success, which must decode.
fn decoded<T: DeserializeOwned>(what: &str, answer: &Answer) -> Result<T, ActorApiError> {
    answer.decode().map_err(|e| ActorApiError::Fatal(format!("{what}: {e}")))
}

impl ActorClient {
    /// [`ActorClient::status`] with the errors of [`ActorCalls`], for the waits.
    pub(crate) async fn read_status(&self, id: &MessageId) -> Result<Option<MessageStatusView>, ActorApiError> {
        let what = format!("Reading message {id}");
        let url = message_path(id).and_then(|p| self.url(&p, &[])).map_err(|e| client_error(&what, e))?;
        let answer = self.call(Method::GET, url, None).await.map_err(|e| client_error(&what, e))?;
        match answer.status {
            StatusCode::OK => decoded(&what, &answer).map(Some),
            StatusCode::NOT_FOUND if answer.problem().problem_type == problem_types::NO_SUCH_MESSAGE => Ok(None),
            _ => Err(unexpected(&what, &answer)),
        }
    }
}

/// Each call is one request on a route of the API: [`create_actor_with`](ActorCalls::create_actor_with) is `PUT
/// /actors/{address}` (`201` created, `200` existed), [`send_message`](ActorCalls::send_message) is `POST
/// /actors/{address}/messages` (`202`, or `200` for a repeated id), [`watch`](ActorCalls::watch) is `PUT /watches`
/// (`201` new, `200` stored already), [`read_state`](ActorCalls::read_state) is `GET /actors/{address}` and
/// [`delete_actor`](ActorCalls::delete_actor) is `DELETE /actors/{address}` (`204`).
/// [`flow_run`](ActorCalls::flow_run) is `GET /flows/{address}`, and `None` from a server without the flow routes. The
/// server checks state and payload against the registered schema (ADR 0026). Called on the client itself, a method of
/// the same name is the client's own, with a [`ClientError`]; these are the ones of a `&dyn ActorCalls`.
///
/// **Retries.** None of its own: a send keeps the client's retry with the same id on transport errors and `503`
/// ([`ActorClient::send_attempts`]), which can only make it arrive once; the other calls are one request. A caller that
/// retries an [`Unavailable`](ActorApiError::Unavailable) send itself gives it an id in [`SendOptions`].
///
/// **Errors**, by the HTTP status of the response, never by the status a problem body claims: `400`, `409`, `413` and
/// `422` are [`Invalid`](ActorApiError::Invalid), as is a request this client cannot build; a `404` of `no-such-type`
/// is [`NoSuchType`](ActorApiError::NoSuchType), of `no-such-instance`
/// [`NoSuchInstance`](ActorApiError::NoSuchInstance), or `None` for a read and `false` for a delete, any other `404`
/// (a wrong base URL) `Fatal`; `408`, `429`, `502`, `503`, `504`, a transport failure and a timeout of the
/// [`reqwest::Client`] are [`Unavailable`](ActorApiError::Unavailable); `401`, `403`, `500`, any other status
/// and a success whose body cannot be read are [`Fatal`](ActorApiError::Fatal). `fixtures/status.json` has the failures
/// as `actorApi`. Each detail names the call and keeps the problem's detail.
///
/// **The HTTP client.** The [`reqwest::Client`] keeps its authentication, TLS, timeouts, redirects and retries, as for
/// the [turn source](crate::turns). A redirect is `Fatal` only with a client that does not follow redirects, as
/// `cicada-app` builds a worker's. A default client follows them, sends a POST again on a `307` or `308`, and gives up
/// after too many with a transport error, which is `Unavailable`; so use a client without redirects.
#[async_trait]
impl ActorCalls for ActorClient {
    async fn create_actor_with(
        &self,
        address: &ActorAddress,
        state: Value,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        let what = format!("Creating {address}");
        let request = CreateActorRequest { state, pinned_to: options.pinned_to, labels: options.labels };
        let body = encode(&request).map_err(|e| client_error(&what, e))?;
        let url = http_path(address).and_then(|p| self.url(&p, &[])).map_err(|e| client_error(&what, e))?;
        let answer = self.call(Method::PUT, url, Some(body)).await.map_err(|e| client_error(&what, e))?;
        match answer.status {
            StatusCode::CREATED | StatusCode::OK => {
                decoded::<CreateActorResponse>(&what, &answer)?;
                Ok(answer.status == StatusCode::CREATED)
            }
            _ => Err(unexpected(&what, &answer)),
        }
    }

    async fn send_message(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        let what = format!("Sending '{message_type}' to {to}");
        let answer = self.send_answer(to, message_type, payload, options).await;
        let answer = answer.map_err(|e| client_error(&what, e))?;
        match answer.status {
            StatusCode::ACCEPTED | StatusCode::OK => receipt(&answer, answer.status == StatusCode::OK)
                .map_err(|e| ActorApiError::Fatal(format!("{what}: {e}"))),
            _ => Err(unexpected(&what, &answer)),
        }
    }

    async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> Result<bool, ActorApiError> {
        let what = format!("Watching {target} by {watcher}");
        let request = WatchRequest { target: target.clone(), watcher: watcher.clone() };
        let body = encode(&request).map_err(|e| client_error(&what, e))?;
        let url = self.url("/watches", &[]).map_err(|e| client_error(&what, e))?;
        let answer = self.call(Method::PUT, url, Some(body)).await.map_err(|e| client_error(&what, e))?;
        match answer.status {
            StatusCode::CREATED | StatusCode::OK => {
                decoded::<WatchView>(&what, &answer)?;
                Ok(answer.status == StatusCode::CREATED)
            }
            _ => Err(unexpected(&what, &answer)),
        }
    }

    async fn read_state(&self, address: &ActorAddress) -> Result<Option<Value>, ActorApiError> {
        let what = format!("Reading {address}");
        let url = http_path(address).and_then(|p| self.url(&p, &[])).map_err(|e| client_error(&what, e))?;
        let answer = self.call(Method::GET, url, None).await.map_err(|e| client_error(&what, e))?;
        match actor_view(&answer) {
            Ok(view) => Ok(view.map(|actor| actor.state)),
            Err(ClientError::Api(_)) => Err(unexpected(&what, &answer)),
            Err(e) => Err(client_error(&what, e)),
        }
    }

    async fn delete_actor(&self, address: &ActorAddress) -> Result<bool, ActorApiError> {
        let what = format!("Deleting {address}");
        let url = http_path(address).and_then(|p| self.url(&p, &[])).map_err(|e| client_error(&what, e))?;
        let answer = self.call(Method::DELETE, url, None).await.map_err(|e| client_error(&what, e))?;
        match answer.status {
            StatusCode::NO_CONTENT => Ok(true),
            _ => match unexpected(&what, &answer) {
                ActorApiError::NoSuchInstance(_) => Ok(false),
                e => Err(e),
            },
        }
    }

    async fn flow_run(&self, address: &ActorAddress) -> Result<Option<FlowRunView>, ActorApiError> {
        let is_ours = |answer: &Answer| {
            let known = [problem_types::NO_SUCH_INSTANCE, problem_types::NO_SUCH_TYPE];
            known.contains(&answer.problem().problem_type.as_str())
        };
        let what = format!("Reading the run {address}");
        let url = self.url(&crate::flows::path(address, ""), &[]).map_err(|e| client_error(&what, e))?;
        let answer = self.call(Method::GET, url, None).await.map_err(|e| client_error(&what, e))?;
        match answer.status {
            // Another program of the host may answer the path; what it says is no run.
            StatusCode::OK => Ok(answer.decode().ok()),
            StatusCode::NOT_FOUND if is_ours(&answer) => Err(unexpected(&what, &answer)),
            StatusCode::FORBIDDEN if self.flow_routes_refuse().await => Err(unexpected(&what, &answer)),
            // Without the route: no such path, or a token check that lets only an operator ask for one.
            StatusCode::NOT_FOUND | StatusCode::FORBIDDEN | StatusCode::METHOD_NOT_ALLOWED => Ok(None),
            _ => Err(unexpected(&what, &answer)),
        }
    }
}

/// The calls of the client.
#[async_trait]
impl ActorCalls for HttpActorApi {
    async fn create_actor_with(
        &self,
        address: &ActorAddress,
        state: Value,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        ActorCalls::create_actor_with(&self.client, address, state, options).await
    }

    async fn send_message(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        ActorCalls::send_message(&self.client, to, message_type, payload, options).await
    }

    async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> Result<bool, ActorApiError> {
        ActorCalls::watch(&self.client, target, watcher).await
    }

    async fn read_state(&self, address: &ActorAddress) -> Result<Option<Value>, ActorApiError> {
        self.client.read_state(address).await
    }

    async fn delete_actor(&self, address: &ActorAddress) -> Result<bool, ActorApiError> {
        ActorCalls::delete_actor(&self.client, address).await
    }

    async fn flow_run(&self, address: &ActorAddress) -> Result<Option<FlowRunView>, ActorApiError> {
        self.client.flow_run(address).await
    }
}

impl ActorApi for HttpActorApi {
    fn node_id(&self) -> &NodeId {
        &self.node_id
    }

    fn hosted_types(&self) -> BTreeSet<TypeName> {
        self.hosted.clone()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn name(kind: Kind) -> &'static str {
        match kind {
            Kind::NoSuchType => "noSuchType",
            Kind::NoSuchInstance => "noSuchInstance",
            Kind::Invalid => "invalid",
            Kind::Unavailable => "unavailable",
            Kind::Fatal => "fatal",
        }
    }

    /// conformance-fixtures, Scenario: Status classification (`HttpActorApi`'s classifier against the `actorApi`
    /// member of `fixtures/status.json`, statuses 100 to 599, whatever the body claims).
    #[test]
    fn every_status_is_classified_as_the_actor_api_fixture_says() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/status.json");
        let data: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(data["format"], 1);
        let api = &data["actorApi"];
        let statuses = |class: &str| -> Vec<u16> {
            api["unexpected"][class].as_array().unwrap().iter().map(|s| s.as_u64().unwrap() as u16).collect()
        };
        let (invalid, unavailable) = (statuses("invalid"), statuses("unavailable"));
        assert_eq!(invalid, [400, 409, 413, 422]);
        assert_eq!(unavailable, [408, 429, 502, 503, 504]);
        let default = api["unexpected"]["default"].as_str().unwrap();
        assert_eq!(default, "fatal");
        let not_found = api["notFound"].as_object().unwrap();
        assert_eq!(not_found["default"], "fatal");
        let problem_types =
            [problem_types::NO_SUCH_TYPE, problem_types::NO_SUCH_INSTANCE, problem_types::NOT_FOUND, "about:blank"];
        for status in 100..=599u16 {
            for problem_type in problem_types {
                let expected = if status == 404 {
                    not_found.get(problem_type).unwrap_or(&not_found["default"]).as_str().unwrap()
                } else if invalid.contains(&status) {
                    "invalid"
                } else if unavailable.contains(&status) {
                    "unavailable"
                } else {
                    default
                };
                // A problem that claims a status of another class does not change the class.
                let claimed = if unavailable.contains(&status) { 400 } else { 503 };
                let text = json!({"type": problem_type, "title": "T", "status": claimed, "detail": "d"}).to_string();
                let answer =
                    Answer { status: StatusCode::from_u16(status).unwrap(), text, applied: Default::default() };
                let error = unexpected("Calling", &answer);
                assert_eq!(name(kind(status, problem_type)), expected, "HTTP {status} {problem_type}");
                let got = match error {
                    ActorApiError::NoSuchType(_) => "noSuchType",
                    ActorApiError::NoSuchInstance(_) => "noSuchInstance",
                    ActorApiError::Invalid(_) => "invalid",
                    ActorApiError::Unavailable(_) => "unavailable",
                    ActorApiError::Fatal(_) => "fatal",
                    other => panic!("{other:?}"),
                };
                assert_eq!(got, expected, "HTTP {status} {problem_type}");
            }
        }
        assert_eq!(api["malformedSuccess"], "fatal");
    }
}
