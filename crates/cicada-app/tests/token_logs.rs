//! The start log of the auth of `serve` (ADR 0087, ADR 0090), in a test binary of its own: tracing caches whether a log
//! line is wanted per call site, so another test that logs the same line without a subscriber at the same time could
//! hide it.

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

/// Scenario: Good tokens (their start log). Scenario: An unknown token (the log holds no token). Scenario: No auth by
/// choice (the warning on loopback). Scenario: Beyond loopback without auth. Scenario: The host authenticates (its
/// start log).
#[tokio::test]
async fn the_start_log_says_how_the_api_is_protected_and_no_log_line_holds_a_token() {
    let log = Out::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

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
    assert!(text.contains("API token check on: 1 worker, 1 operator tokens"), "{text}");
    assert!(text.contains("refused") && text.contains("needs the operator scope"), "the refusals are logged: {text}");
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
    assert!(text.contains("API token check on: 1 worker, 0 operator tokens"), "{text}");
}
