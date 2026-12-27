//! The logs of the auth of `serve` (ADR 0087, ADR 0090, ADR 0126), in a test binary of its own: tracing caches whether
//! a log line is wanted per call site, so another test that logs the same line without a subscriber at the same time
//! could hide it.

mod common;

use std::sync::Arc;

use axum::Router;
use axum::http::{StatusCode, header};
use axum::routing::delete;
use cicada_app::App;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::Notify;

use crate::common::{CounterActor, Out, Running, TempDb, eventually};

/// The log of this thread, every level of it, while the guard lives.
fn capture() -> (Out, tracing::subscriber::DefaultGuard) {
    let log = Out::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    (log, tracing::subscriber::set_default(subscriber))
}

const WORKER_TOKEN: &str = "worker-0123456789abcdef0123456789abcdef";
const UNKNOWN_TOKEN: &str = "unknown-0123456789abcdef0123456789abcdef";

fn hash(token: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Scenario: Good tokens (their start log). Scenario: An unknown token (the log holds no token). Scenario: No auth by
/// choice (the warning on loopback). Scenario: Beyond loopback without auth. Scenario: The host authenticates (its
/// start log).
#[tokio::test]
async fn the_start_log_says_how_the_api_is_protected_and_no_log_line_holds_a_token() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let operator = "operator-0123456789abcdef0123456789abcdef";
    let lines = format!("# one of each\nworker sha256:{}\noperator sha256:{}\n", hash(WORKER_TOKEN), hash(operator));
    let app = App::new().host(CounterActor).tokens(lines);
    let (node, base) = Running::serve(app, &db.env(), &["myapp", "serve", "--listen", "127.0.0.1:0"]).await;
    let http = reqwest::Client::new();
    for (path, token) in [("/actors", WORKER_TOKEN), ("/actors", UNKNOWN_TOKEN), ("/leases", WORKER_TOKEN)] {
        let status = http
            .get(format!("{base}{path}"))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .send()
            .await
            .unwrap()
            .status();
        assert!(status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED, "{path}: {status}");
    }
    node.stop().await.unwrap();
    let text = log.text();
    assert!(
        text.contains("API token check on: 0 read, 1 worker, 1 operator tokens; 0 of 1 worker tokens limited to types"),
        "{text}"
    );
    assert!(
        text.contains("refused") && text.contains("needs the read or operator scope"),
        "the refusals are logged: {text}"
    );
    for secret in [WORKER_TOKEN, UNKNOWN_TOKEN, operator, "Bearer"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }

    let loopback = TempDb::new();
    let args = ["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"];
    let (node, _) = Running::serve(App::new().host(CounterActor), &loopback.env(), &args).await;
    node.stop().await.unwrap();
    let text = log.text();
    let off: Vec<&str> = text.lines().filter(|l| l.contains("API token check off")).collect();
    assert_eq!(off.len(), 1, "{text}");
    assert!(
        off[0].contains("WARN") && off[0].contains("(--no-auth): every program that reaches 127.0.0.1:"),
        "{}",
        off[0]
    );
    assert!(off[0].contains("only requests of web pages are refused"), "{}", off[0]);

    let host = TempDb::new();
    let app = App::new().host(CounterActor).host_auth();
    let (node, _) = Running::serve(app, &host.env(), &["myapp", "serve", "--listen", "127.0.0.1:0"]).await;
    node.stop().await.unwrap();
    let text = log.text();
    let line = text.lines().find(|l| l.contains("the host authenticates")).unwrap_or_else(|| panic!("{text}"));
    assert!(
        line.contains("INFO") && line.trim_end().ends_with("API token check off: the host authenticates"),
        "{line}"
    );

    let open = TempDb::new();
    let mut env = open.env();
    env.insert("CICADA_NO_AUTH".into(), "true".into());
    let (node, _) =
        Running::serve(App::new().host(CounterActor), &env, &["myapp", "serve", "--listen", "0.0.0.0:0"]).await;
    node.stop().await.unwrap();
    let text = log.text();
    assert!(text.contains("WARN") && text.contains("every program that reaches 0.0.0.0:"), "{text}");

    // app, Scenario: Serve asks once (the start log of the tokens of `App::tokens_with`).
    let asked = TempDb::new();
    let line = format!("worker sha256:{}\n", hash(WORKER_TOKEN));
    let app = App::new().host(CounterActor).tokens_with(move || Ok(line));
    let (node, _) = Running::serve(app, &asked.env(), &["myapp", "serve", "--listen", "127.0.0.1:0"]).await;
    node.stop().await.unwrap();
    let text = log.text();
    assert!(text.contains("API token check on: 0 read, 1 worker, 0 operator tokens"), "{text}");
}

/// What the log says of the operator's writes: the end of each line, without the time.
fn audited(log: &Out) -> Vec<String> {
    let text = log.text();
    let ends = text.lines().filter_map(|line| line.split_once(" INFO cicada::audit: "));
    ends.map(|(_, end)| end.to_owned()).collect()
}

/// `serve` with `app` and `more` flags, and `calls`: a token, method, path and body each.
async fn serve_and_call(app: App, more: &[&str], calls: &[(Option<&str>, &str, &str, &str)]) {
    let db = TempDb::new();
    let args = [&["myapp", "serve", "--listen", "127.0.0.1:0"], more].concat();
    let (node, base) = Running::serve(app.host(CounterActor), &db.env(), &args).await;
    for (token, method, path, body) in calls {
        let request = reqwest::Client::new().request(method.parse().unwrap(), format!("{base}{path}"));
        let request = token.iter().fold(request, |request, token| request.bearer_auth(token));
        request.body((*body).to_owned()).send().await.unwrap();
    }
    node.stop().await.unwrap();
}

/// One line for each write that only an operator may do, refused ones too, with the name of the token and never the
/// body or the token. What a worker may do and what reads has no line.
#[tokio::test]
async fn the_log_names_who_sent_a_write_that_needs_operator_and_not_its_body() {
    let (log, _logging) = capture();
    let (named, unnamed) = ("operator-0123456789abcdef0123456789abcdef", "unnamed-0123456789abcdef0123456789abcdef");
    let lines = format!(
        "operator sha256:{} arjan\noperator sha256:{}\nread,worker sha256:{} vm1\n",
        hash(named),
        hash(unnamed),
        hash(WORKER_TOKEN)
    );
    let calls = [
        (Some(named), "PUT", "/actors/counter/c1", r#"{"state":{"count":0}}"#),
        (Some(named), "POST", "/actors/counter/c1/messages", r#"{"payload":{"type":"Add","amount":1}}"#),
        (Some(named), "GET", "/actors", ""),
        (Some(named), "HEAD", "/no/such/route", ""),
        (Some(named), "POST", "/actors/counter/c1/mailbox/pause", ""),
        (Some(named), "POST", "/messages/bulk-cancel?note=s3cret", r#"{"filter":"s3cret-body"}"#),
        (Some(unnamed), "DELETE", "/actors/counter/c1", ""),
        (Some(WORKER_TOKEN), "DELETE", "/types/counter", ""),
        (Some(UNKNOWN_TOKEN), "POST", "/actors/counter/c1/mailbox/purge", ""),
        (None, "POST", "/no/such/route", ""),
    ];
    serve_and_call(App::new().tokens(lines), &[], &calls).await;
    let expected = [
        "token=arjan method=POST path=/actors/counter/c1/mailbox/pause status=204",
        "token=arjan method=POST path=/messages/bulk-cancel status=400",
        "token=unnamed method=DELETE path=/actors/counter/c1 status=204",
        "token=vm1 method=DELETE path=/types/counter status=403",
        "token=unknown method=POST path=/actors/counter/c1/mailbox/purge status=401",
        "token=unknown method=POST path=/no/such/route status=401",
    ];
    assert_eq!(audited(&log), expected);
    let text = log.text();
    for secret in ["s3cret", named, unnamed, WORKER_TOKEN, UNKNOWN_TOKEN, "Bearer"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }

    let delete = [(None, "DELETE", "/actors/counter/c1", "")];
    serve_and_call(App::new(), &["--no-auth"], &delete).await;
    serve_and_call(App::new().host_auth(), &[], &delete).await;
    let without = ["none", "host"].map(|who| format!("token={who} method=DELETE path=/actors/counter/c1 status=404"));
    assert_eq!(audited(&log)[expected.len()..], without);
}

/// Sends `method path` as they are, which no client library does, and leaves the connection open.
async fn send_raw(base: &str, method: &str, path: &str) -> TcpStream {
    let mut connection = TcpStream::connect(base.strip_prefix("http://").unwrap()).await.unwrap();
    let request = format!("{method} {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n");
    connection.write_all(request.as_bytes()).await.unwrap();
    connection
}

/// A write whose client goes away before the answer may take effect, so it has its line too.
#[tokio::test]
async fn a_write_whose_client_goes_away_is_logged_as_unanswered() {
    let (log, _logging) = capture();
    let begun = Arc::new(Notify::new());
    let handler = begun.clone();
    let slow = Router::new().route(
        "/slow",
        delete(move || async move {
            handler.notify_one();
            std::future::pending::<()>().await
        }),
    );
    let db = TempDb::new();
    let app = App::new().host(CounterActor).routes(|_| slow);
    let args = ["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"];
    let (node, base) = Running::serve(app, &db.env(), &args).await;
    let connection = send_raw(&base, "DELETE", "/slow").await;
    begun.notified().await;
    assert_eq!(audited(&log), [""; 0], "the write runs");
    drop(connection);
    eventually("the line", || async { !audited(&log).is_empty() }).await;
    node.stop().await.unwrap();
    assert_eq!(audited(&log), ["token=none method=DELETE path=/slow status=unanswered"]);
}

/// Who has no token writes no field and no line of their own into the log, nor a long one, and the path is the one that
/// the client asked for.
#[tokio::test]
async fn a_path_is_logged_as_one_short_ascii_text_with_the_prefix_of_the_host() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let lines = format!("operator sha256:{}\n", hash(WORKER_TOKEN));
    let app = App::new().host(CounterActor).tokens(lines).http(|api, _| Router::new().nest("/api", api));
    let (node, base) = Running::serve(app, &db.env(), &["myapp", "serve", "--listen", "127.0.0.1:0"]).await;
    let forged = "/api/actors/counter/a\u{85}INFO\u{a0}cicada::audit:\u{2028}token=arjan\u{9b}\"";
    for path in [forged, &format!("/api/actors/counter/{}", "a".repeat(60_000))] {
        let mut answer = String::new();
        send_raw(&base, "DELETE", path).await.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
    }
    node.stop().await.unwrap();
    let encoded = "/api/actors/counter/a%C2%85INFO%C2%A0cicada::audit:%E2%80%A8token=arjan%C2%9B%22";
    let cut = format!("/api/actors/counter/{}<cut>", "a".repeat(1024 - "/api/actors/counter/".len()));
    let expected = [encoded, &cut];
    assert_eq!(audited(&log), expected.map(|path| format!("token=unknown method=DELETE path={path} status=401")));
    let text = log.text();
    let refused: Vec<&str> = text.lines().filter(|line| line.contains("API token check: ")).collect();
    assert_eq!(refused.len(), 2, "{refused:?}");
    for (line, path) in refused.iter().zip(expected) {
        assert!(line.ends_with(&format!("API token check: DELETE {path} refused: No Authorization header")), "{line}");
    }
}
