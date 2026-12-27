//! The download of a file over loopback HTTP, from a server that is slow or breaks off. The real routes are tested in
//! `cicada-containers` and `cicada-server`, as this crate may not depend on them (ADR 0056).

mod common;

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::RawQuery;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use cicada::ActorAddress;
use cicada_client::{ActorClient, ClientError};
use futures::{StreamExt, stream};

use common::serve;

fn job() -> ActorAddress {
    ActorAddress::parse("ci.build/a").unwrap()
}

/// Answers `parts`, one per 200 ms, under a `Content-Length` of `size`.
fn slow(size: usize, parts: &'static [&'static str]) -> Response {
    let parts = stream::iter(parts).then(|part| async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        Ok::<_, std::io::Error>(*part)
    });
    ([("content-length", size.to_string())], Body::from_stream(parts)).into_response()
}

async fn client(answer: fn(String) -> Response) -> ActorClient {
    let route = get(move |RawQuery(query): RawQuery| async move { answer(query.unwrap_or_default()) });
    let base = serve(Router::new().route("/containers/{type}/{key}/files/content", route)).await;
    ActorClient::with_client(base, reqwest::Client::builder().timeout(Duration::from_millis(300)).build().unwrap())
}

#[tokio::test]
async fn a_file_may_take_longer_than_the_timeout_of_the_client() {
    let client = client(|query| {
        assert_eq!(query, "path=%2Fout%2Fa%26b+c.txt");
        slow(9, &["one", "two", "six"])
    })
    .await;
    let mut file = client.download_container_file(&job(), "/out/a&b c.txt").await.unwrap().unwrap();
    assert_eq!(file.size(), Some(9));
    assert_eq!(file.chunk().await.unwrap().unwrap(), b"one");
    assert_eq!(file.bytes().await.unwrap(), b"twosix");
}

#[tokio::test]
async fn a_file_that_is_cut_off_is_an_error() {
    let client = client(|_| slow(9, &["one"])).await;
    let file = client.download_container_file(&job(), "/out/a.txt").await.unwrap().unwrap();
    assert!(matches!(file.bytes().await, Err(ClientError::Http(_))));
}

#[tokio::test]
async fn only_a_missing_file_or_job_is_none() {
    fn answer(query: String) -> Response {
        let kind = query.strip_prefix("path=").unwrap();
        let status = if kind == "output-store-unavailable" { 503 } else { 404 };
        let body = serde_json::json!({
            "type": format!("urn:cicada:problem:{kind}"), "title": "t", "status": status, "detail": "d",
            "instance": "/x",
        });
        let status = StatusCode::from_u16(status).unwrap();
        (status, [("content-type", "application/problem+json")], body.to_string()).into_response()
    }
    let client = client(answer).await;
    for kind in ["no-such-file", "no-such-instance"] {
        assert!(client.download_container_file(&job(), kind).await.unwrap().is_none(), "{kind}");
    }
    for kind in ["no-such-type", "output-store-unavailable"] {
        let error = client.download_container_file(&job(), kind).await.unwrap_err();
        assert!(error.problem().is_some_and(|problem| problem.problem_type.ends_with(kind)), "{error}");
    }
}
