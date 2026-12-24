//! A run's transcript over HTTP: `GET /agent-runs/{type}/{key}/transcript` as Server-Sent Events, the router of
//! [`AgentRuns::transcript_router`](crate::AgentRuns::transcript_router), which the host merges.

use std::convert::Infallible;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::rejection::PathRejection;
use axum::extract::{OriginalUri, Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use cicada::api::{Problem, problem_types};
use cicada::runtime::ActorSystem;
use cicada::store::StoreError;
use cicada::{ActorAddress, ActorRef, OpError};
use cicada_actors::FlowRun;
use futures::{Stream, StreamExt};
use serde::Deserialize;

use crate::run::{AgentRun, Runs};
use crate::transcript::{self, Item, Items, MAX_TRANSCRIPT_BYTES, Readers, TranscriptError, TranscriptLine};

/// The longest time without output before a keep-alive comment, as on `GET /changes`.
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// The media type of a problem body.
const PROBLEM_JSON: &str = "application/problem+json";

/// The header with which `EventSource` connects again after the last `id` it got.
const LAST_EVENT_ID: &str = "last-event-id";

/// What the route shares between its requests.
struct Route<R> {
    readers: Readers,
    system: ActorSystem,
    runs: PhantomData<fn() -> R>,
}

/// The path's parameter, by name, so that a host may nest the router under a path with parameters of its own.
#[derive(Deserialize)]
struct KeyPath {
    key: String,
}

/// The router of the runs `R`'s transcripts on `system`, with `readers`.
pub(crate) fn router<R: Runs>(readers: Readers, system: ActorSystem) -> Router {
    let route = Arc::new(Route::<R> { readers, system, runs: PhantomData });
    Router::new().route(&format!("/agent-runs/{}/{{key}}/transcript", R::TYPE), get(transcript::<R>)).with_state(route)
}

/// The handler: the answers before the stream, then the stream.
async fn transcript<R: Runs>(
    State(route): State<Arc<Route<R>>>,
    OriginalUri(uri): OriginalUri,
    key: Result<Path<KeyPath>, PathRejection>,
    headers: HeaderMap,
) -> Response {
    let instance = uri.path_and_query().map_or_else(|| uri.path().to_owned(), |pq| pq.as_str().to_owned());
    // Decoded once by axum, as `/actors/{type}/{key}` decodes it; one that does not decode is no run.
    let Ok(Path(KeyPath { key })) = key else {
        return not_found(&instance, "The key does not decode");
    };
    let Ok(address) = FlowRun::<AgentRun<R>>::named(key.as_str()).address() else {
        return not_found(&instance, &format!("{} refuses the key", R::TYPE));
    };
    let from = match from_seq(&uri, &headers) {
        Ok(from) => from,
        Err(detail) => {
            return problem(&instance, StatusCode::BAD_REQUEST, problem_types::BAD_REQUEST, "Bad request", detail);
        }
    };
    match transcript::read::<R>(route.readers.clone(), &route.system, address.clone(), from).await {
        Ok(Some(lines)) => event_stream(events::<R>(address, lines.into_items())),
        Ok(None) => not_found(&instance, &format!("No run {} of {}", key, R::TYPE)),
        // The lookup failed: a `200` that ends at once, so `EventSource` connects again rather than give up.
        Err(error) => event_stream(futures::stream::once(async move { failed::<R>(&address, &error) })),
    }
}

/// The first `seq` to give: after a `Last-Event-ID`, else `from`, else 1.
fn from_seq(uri: &Uri, headers: &HeaderMap) -> Result<u64, &'static str> {
    if let Some(last) = headers.get(LAST_EVENT_ID) {
        let last: u64 =
            last.to_str().ok().and_then(|text| text.parse().ok()).ok_or("Last-Event-ID is not a whole number")?;
        return Ok(last.saturating_add(1));
    }
    let Query(query) = Query::<Vec<(String, String)>>::try_from_uri(uri).map_err(|_| "The query does not parse")?;
    match query.iter().find(|(name, _)| name == "from") {
        Some((_, from)) => from.parse().map_err(|_| "from is not a whole number"),
        None => Ok(1),
    }
}

/// The events of `items`: each line as an `event` with its `seq` as `id`, an oversized transcript file as a `notice`,
/// then `end` at its end, or `failed` for its error, logged with the run's `address`; the transcript is dropped with
/// the last one.
fn events<R: Runs>(address: ActorAddress, items: Items) -> impl Stream<Item = Result<Event, Infallible>> + Send {
    futures::stream::unfold(Some((address, items)), |state| async move {
        let (address, mut items) = state?;
        match items.next().await {
            Some(Ok(Item::Line(line))) => Some((event(&line), Some((address, items)))),
            Some(Ok(Item::Oversized(size))) => Some((notice(size), Some((address, items)))),
            Some(Err(error)) => Some((failed::<R>(&address, &error), None)),
            None => Some((Ok(Event::default().event("end").data("{}")), None)),
        }
    })
}

/// The `event` of one line.
fn event(line: &TranscriptLine) -> Result<Event, Infallible> {
    Ok(Event::default().id(line.seq.to_string()).event("event").data(&line.line))
}

/// The `notice` that the transcript file of `size` bytes is over the cap, for a person reading the page. It has no
/// `id`, so `EventSource` keeps the last event's.
fn notice(size: u64) -> Result<Event, Infallible> {
    let message = format!(
        "the run's transcript file is {size} bytes, more than the {MAX_TRANSCRIPT_BYTES} a node reads: from here on \
         the events come from the stored log, where a long event is cut"
    );
    Ok(Event::default().event("notice").data(serde_json::json!({ "message": message }).to_string()))
}

/// The `failed` event of `error` (not `error`, which `EventSource` fires itself): only the kind of failure, as the
/// error's text can name a store's bucket or database; the error itself goes to the log, with the run at `address`.
fn failed<R: Runs>(address: &ActorAddress, error: &TranscriptError) -> Result<Event, Infallible> {
    if matches!(error, TranscriptError::Actors(OpError::Store(StoreError::Unavailable(_)))) {
        tracing::warn!(
            runs = R::TYPE,
            run = %address,
            %error,
            "a run's transcript failed: the actors' store is unavailable"
        );
    } else {
        tracing::error!(runs = R::TYPE, run = %address, %error, "a run's transcript failed");
    }
    let data = serde_json::json!({"message": format!("{}; see the node's log", kind(error))});
    Ok(Event::default().event("failed").data(data.to_string()))
}

/// The kind of `error`, for a person reading the page.
fn kind(error: &TranscriptError) -> &'static str {
    match error {
        TranscriptError::Outputs(_) => "the output store failed",
        TranscriptError::Runtime(_) => "the container runtime failed",
        TranscriptError::Follow(_) => "the follow of the container's log failed",
        TranscriptError::Actors(_) => "the actors' store failed",
        TranscriptError::Run(_) => "the run could not be read",
    }
}

/// The `200 text/event-stream` response of `events`, with keep-alive comments and the proxy hint, as `GET /changes`.
fn event_stream(events: impl Stream<Item = Result<Event, Infallible>> + Send + 'static) -> Response {
    let sse = Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE).text("keep-alive"));
    ([(HeaderName::from_static("x-accel-buffering"), HeaderValue::from_static("no"))], sse).into_response()
}

/// A `404 not-found`.
fn not_found(instance: &str, detail: &str) -> Response {
    problem(instance, StatusCode::NOT_FOUND, problem_types::NOT_FOUND, "Not found", detail)
}

/// A problem response of the core's [`Problem`].
fn problem(instance: &str, status: StatusCode, problem_type: &str, title: &str, detail: &str) -> Response {
    let body = Problem {
        problem_type: problem_type.to_owned(),
        title: title.to_owned(),
        status: status.as_u16(),
        detail: Some(detail.to_owned()),
        instance: Some(instance.to_owned()),
    };
    let json = serde_json::to_vec(&body).unwrap_or_default();
    (status, [(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON))], json).into_response()
}
