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
use cicada::ActorRef;
use cicada::api::{Problem, problem_types};
use cicada::runtime::ActorSystem;
use cicada_actors::FlowRun;
use futures::{Stream, StreamExt};
use serde::Deserialize;

use crate::run::{AgentRun, Runs};
use crate::transcript::{self, Readers, Transcript, TranscriptError, TranscriptLine};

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
    match transcript::read::<R>(route.readers.clone(), &route.system, address, from).await {
        Ok(Some(lines)) => event_stream(events(lines)),
        Ok(None) => not_found(&instance, &format!("No run {} of {}", key, R::TYPE)),
        // The lookup failed: a `200` that ends at once, so `EventSource` connects again rather than give up.
        Err(error) => event_stream(futures::stream::once(async move { failed(&error) })),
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

/// The events of `lines`: each line as an `event` with its `seq` as `id`, then `end` at its end, or `failed` for its
/// error; the transcript is dropped with the last one.
fn events(lines: Transcript) -> impl Stream<Item = Result<Event, Infallible>> + Send {
    futures::stream::unfold(Some(lines), |lines| async move {
        let mut lines = lines?;
        match lines.next().await {
            Some(Ok(line)) => Some((event(&line), Some(lines))),
            Some(Err(error)) => Some((failed(&error), None)),
            None => Some((Ok(Event::default().event("end").data("{}")), None)),
        }
    })
}

/// The `event` of one line.
fn event(line: &TranscriptLine) -> Result<Event, Infallible> {
    Ok(Event::default().id(line.seq.to_string()).event("event").data(&line.line))
}

/// The `failed` event of `error`: not `error`, which `EventSource` fires itself.
fn failed(error: &TranscriptError) -> Result<Event, Infallible> {
    let data = serde_json::json!({"message": error.to_string()});
    Ok(Event::default().event("failed").data(data.to_string()))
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
