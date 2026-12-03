//! The warning of `serve` when it cannot write `Listening on`, in a test binary of its own: tracing caches whether a log
//! line is wanted per call site, so another test that logs the same line without a subscriber could hide it.

mod common;

use std::sync::{Arc, Mutex};

use cicada_app::App;

use crate::common::{Broken, CounterActor, Out, Running, TempDb, eventually};

/// Scenario: The output fails (the warning in the log).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_write_of_listening_on_is_logged_as_a_warning() {
    let log = Out::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    // Global: `serve` runs on the threads of the runtime, not only on this one.
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let db = TempDb::new();
    let listen = Arc::new(Mutex::new(None));
    let record = listen.clone();
    let app = App::new().host(CounterActor).http_with(move |api, _, ctx| {
        *record.lock().unwrap() = Some(ctx.listen);
        api
    });
    let node =
        Running::spawn_writing(app, &db.env(), &["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"], Broken);
    eventually("serve took requests", || async { log.text().contains("Serving the HTTP API on") }).await;
    node.stop().await.expect("exit code 0");
    let text = log.text();
    let address = listen.lock().unwrap().expect("the routes were built");
    let warned: Vec<&str> =
        text.lines().filter(|l| l.contains("cannot write \"Listening on\" to the output")).collect();
    assert_eq!(warned.len(), 1, "{text}");
    assert!(warned[0].contains("WARN") && warned[0].ends_with("the pipe is closed"), "{}", warned[0]);
    assert!(text.contains(&format!("Serving the HTTP API on {address}")), "{text}");
}
