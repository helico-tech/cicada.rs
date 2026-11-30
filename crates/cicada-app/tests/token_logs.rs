//! The log of the token check of `serve` (ADR 0087), in a test binary of its own: tracing caches whether a log line is
//! wanted per call site, so another test that logs the same line without a subscriber at the same time could hide it.

mod common;

use axum::http::{StatusCode, header};
use cicada_app::App;

use crate::common::{CounterActor, Out, Running, TempDb};

const WORKER_TOKEN: &str = "worker-0123456789abcdef0123456789abcdef";
const UNKNOWN_TOKEN: &str = "unknown-0123456789abcdef0123456789abcdef";

fn hash(token: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Scenario: A good file (its start log). Scenario: An unknown token (the log holds no token). Scenario: No file (the
/// `info` line on loopback). Scenario: Beyond loopback without a file.
#[tokio::test]
async fn the_start_log_counts_the_tokens_and_no_log_line_holds_a_token() {
    let log = Out::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let db = TempDb::new();
    let tokens = tempfile::NamedTempFile::new().unwrap();
    let operator = "operator-0123456789abcdef0123456789abcdef";
    std::fs::write(
        tokens.path(),
        format!("# one of each\nworker sha256:{}\noperator sha256:{}\n", hash(WORKER_TOKEN), hash(operator)),
    )
    .unwrap();
    let mut env = db.env();
    env.insert("CICADA_TOKENS_FILE".into(), tokens.path().display().to_string());
    let (node, base) =
        Running::serve(App::new().host(CounterActor), &env, &["myapp", "serve", "--listen", "127.0.0.1:0"]).await;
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
    assert!(text.contains("API token check on: 1 worker, 1 operator tokens"), "{text}");
    assert!(text.contains("refused") && text.contains("needs the operator scope"), "the refusals are logged: {text}");
    for secret in [WORKER_TOKEN, UNKNOWN_TOKEN, operator, "Bearer"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }

    let loopback = TempDb::new();
    let (node, _) =
        Running::serve(App::new().host(CounterActor), &loopback.env(), &["myapp", "serve", "--listen", "127.0.0.1:0"])
            .await;
    node.stop().await.unwrap();
    let text = log.text();
    let off: Vec<&str> = text.lines().filter(|l| l.contains("API token check off")).collect();
    assert_eq!(off.len(), 1, "{text}");
    assert!(off[0].contains("INFO") && off[0].trim_end().ends_with("API token check off"), "on loopback: {}", off[0]);

    let open = TempDb::new();
    let (node, _) =
        Running::serve(App::new().host(CounterActor), &open.env(), &["myapp", "serve", "--listen", "0.0.0.0:0"]).await;
    node.stop().await.unwrap();
    let text = log.text();
    assert!(text.contains("WARN") && text.contains("API token check off, listening on 0.0.0.0"), "{text}");
}
