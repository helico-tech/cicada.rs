//! The log of a container job over loopback HTTP, from a server that breaks its streams: the client goes on after the
//! last line. The real routes are tested in `cicada-containers`, which this crate may not depend on (ADR 0056).

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{RawQuery, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use cicada::ActorAddress;
use cicada::api::containers::{ContainerJobStatus, ContainerLogSource};
use cicada_client::{ActorClient, ClientError, ContainerLogEvent, ContainerLogFollow, ContainerLogQuery};
use futures::StreamExt;
use serde_json::json;

use common::serve;

/// The bodies of the answers to come, the last one again and again, and the queries so far.
#[derive(Clone, Default)]
struct Script(Arc<Mutex<(Vec<String>, Vec<String>)>>);

async fn log(State(script): State<Script>, RawQuery(query): RawQuery) -> Response {
    let mut script = script.0.lock().unwrap();
    script.1.push(query.unwrap_or_default());
    let body = if script.0.len() > 1 { script.0.remove(0) } else { script.0[0].clone() };
    if body.is_empty() {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
}

impl Script {
    /// A client of a server that answers with `bodies`; an empty one is a `502`.
    async fn client(&self, bodies: Vec<String>) -> ActorClient {
        self.0.lock().unwrap().0 = bodies;
        let routes = Router::new().route("/containers/{type}/{key}/log/stream", get(log)).with_state(self.clone());
        ActorClient::new(serve(routes).await)
    }

    fn queries(&self) -> Vec<String> {
        self.0.lock().unwrap().1.clone()
    }
}

fn source(source: &str) -> String {
    format!("event: source\ndata: {}\n\n", json!({"source": source, "pinnedTo": null}))
}

fn line(text: &str, position: Option<&str>) -> String {
    let data = json!({"text": text, "stream": position.map(|_| "out"), "time": null, "position": position});
    format!("event: line\ndata: {data}\n{}\n", position.map(|at| format!("id: {at}\n")).unwrap_or_default())
}

fn end() -> String {
    "event: end\ndata: {\"status\":\"succeeded\",\"cut\":false}\n\n".to_owned()
}

async fn follow(client: &ActorClient, query: ContainerLogQuery) -> ContainerLogFollow {
    let job = ActorAddress::parse("cicada.container/a").unwrap();
    client.follow_container_log(&job, &query).await.unwrap().expect("a log")
}

/// The texts of the lines to the end of the log, and its status.
async fn read(mut log: ContainerLogFollow) -> (Vec<String>, Option<ContainerJobStatus>) {
    let mut lines = Vec::new();
    loop {
        match log.next().await.expect("an end").unwrap() {
            ContainerLogEvent::Line(line) => lines.push(line.text),
            ContainerLogEvent::End(end) => {
                assert!(log.next().await.is_none());
                return (lines, end.status);
            }
            ContainerLogEvent::Source(origin) => assert_ne!(origin.source, ContainerLogSource::None),
            other => panic!("{other:?}"),
        }
    }
}

/// A line of 16 KiB of control characters is six times as long in JSON.
#[tokio::test]
async fn a_lost_stream_goes_on_after_the_last_line() {
    let script = Script::default();
    let long = "\u{1}".repeat(16 * 1024);
    let failed = "event: failed\ndata: {\"message\":\"the output store failed\"}\n\n";
    let client = script
        .client(vec![
            source("container") + &line("one", Some("1.100:1")) + &line(&long, Some("2.100:2")),
            source("store") + &line("three", Some("3.")) + "event: line\ndata: {\"text\": \"cut o",
            source("store") + failed,
            source("store") + "event: later\ndata: unknown\n\n" + &line("four", Some("4.101:1")) + &end(),
        ])
        .await;
    let (lines, status) = read(follow(&client, ContainerLogQuery::new().tail(5).limit(9)).await).await;
    assert_eq!(lines, ["one", &long, "three", "four"]);
    assert_eq!(status, Some(ContainerJobStatus::Succeeded));
    assert_eq!(script.queries(), ["tail=5", "cursor=2.100%3A2", "cursor=3.", "cursor=3."]);
}

/// The tail in a job's end has no positions: a new connection gives it from its first line again.
#[tokio::test]
async fn a_lost_tail_repeats_no_line() {
    let script = Script::default();
    let (one, two) = (line("one", None), line("two", None));
    let client = script.client(vec![source("tail") + &one, source("tail") + &one + &two + &end()]).await;
    assert_eq!(read(follow(&client, ContainerLogQuery::new()).await).await.0, ["one", "two"]);
}

#[tokio::test(start_paused = true)]
async fn the_sixth_failure_in_a_row_ends_the_stream() {
    let script = Script::default();
    let client = script.client(vec![source("container") + &line("one", Some("1.100:1")), String::new()]).await;
    // While a blocking task runs, no time passes by itself: the socket gets the time it needs.
    let (first_line, wait) = std::sync::mpsc::channel::<()>();
    let still = tokio::task::spawn_blocking(move || wait.recv_timeout(Duration::from_secs(8)));
    let mut log = follow(&client, ContainerLogQuery::new()).await;
    assert!(matches!(log.next().await, Some(Ok(ContainerLogEvent::Source(_)))));
    assert!(matches!(log.next().await, Some(Ok(ContainerLogEvent::Line(_)))));
    first_line.send(()).unwrap();
    still.await.unwrap().unwrap();
    let started = tokio::time::Instant::now();
    // A `502`, or no answer in time, as time passes while the client waits for the socket.
    assert!(matches!(log.next().await, Some(Err(ClientError::Api(_) | ClientError::Body(_)))));
    assert!(started.elapsed() >= Duration::from_secs(1 + 2 + 4 + 8 + 16), "{:?}", started.elapsed());
    assert!(log.next().await.is_none());
}

/// A node says where the log goes on before its first line, and a tail is not asked for again: it would drop the lines
/// that come meanwhile.
#[tokio::test]
async fn a_stream_that_is_lost_before_its_first_line_loses_none() {
    let script = Script::default();
    let origin = json!({"source": "container", "pinnedTo": null, "position": "0."});
    let waiting = format!("event: source\ndata: {origin}\nid: 0.\n\n");
    let lines = line("one", Some("1.100:1")) + &line("two", Some("2.100:2"));
    let client = script.client(vec![waiting.clone(), waiting + &lines + &end()]).await;
    assert_eq!(read(follow(&client, ContainerLogQuery::new().tail(1)).await).await.0, ["one", "two"]);
    assert_eq!(script.queries(), ["tail=1", "cursor=0."]);
}

/// Time that passes 25 times as fast as real time. It never jumps, so a socket gets the time that it needs.
fn quick_time() {
    tokio::spawn(async {
        loop {
            tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(20))).await.unwrap();
            tokio::time::advance(Duration::from_millis(500)).await;
        }
    });
}

/// Seven outages, each after a new line: every one has its own five tries.
#[tokio::test(start_paused = true)]
async fn failures_with_new_lines_between_them_do_not_add_up() {
    quick_time();
    let script = Script::default();
    let failed = "event: failed\ndata: {\"message\":\"the output store failed\"}\n\n";
    let names: Vec<String> = (1..=7).map(|n| n.to_string()).collect();
    let mut bodies: Vec<String> =
        names.iter().map(|n| source("store") + &line(n, Some(&format!("{n}."))) + failed).collect();
    bodies.push(source("store") + &end());
    let client = script.client(bodies).await;
    assert_eq!(read(follow(&client, ContainerLogQuery::new()).await).await.0, names);

    // Without a new line they do.
    let client = script.client(vec![source("store") + failed]).await;
    let mut log = follow(&client, ContainerLogQuery::new()).await;
    let before = script.queries().len();
    let error = loop {
        match log.next().await.unwrap() {
            Ok(event) => assert!(matches!(event, ContainerLogEvent::Source(_))),
            Err(error) => break error,
        }
    };
    assert_eq!(error.status(), Some(503));
    assert_eq!(script.queries().len() - before, 5);
}
