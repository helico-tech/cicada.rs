//! What the log says of a step that fails (ADR 0113), at the default level and next to the turn log. The one test of
//! its file: tracing caches per call site whether a line is wanted, so a test without a subscriber beside it hides
//! lines.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::observer::TurnLog;
use cicada::prelude::*;
use cicada_actors::{Flow, FlowActor, FlowRun, Step, StepOptions};
use cicada_test::TestActors;

/// A flow of the step `call`, which always fails, under the policy of the input or, without one, the flow's.
struct Down;

impl Flow for Down {
    const TYPE: &'static str = "test.down";
    type Input = Option<RetryPolicy>;
    type Output = ();

    async fn run(&self, step: &mut Step, retry: Option<RetryPolicy>) -> HandlerResult {
        step.run_with("call", StepOptions { retry }, |_key| async { Err("connection refused") }).await
    }
}

/// The log of the current thread.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The lines about the error that a run with `retry` logs at the default level.
async fn logged(retry: Option<RetryPolicy>) -> Vec<String> {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);
    let node = TestActors::builder().with(|node| node.host(FlowActor::new(Down)).observe(TurnLog));
    let test = node.build().await.unwrap();
    FlowRun::<Down>::named("k").start(test.system(), retry).await.unwrap();
    test.run_until_idle().await;
    test.advance_time_by(Duration::from_secs(300)).await;
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    text.lines().filter(|line| line.contains("connection refused")).map(str::to_owned).collect()
}

/// Scenario: Each failed attempt of a step is one line, under a policy of its own and under the flow's, and the run
/// that ends by it is one more.
#[tokio::test(start_paused = true)]
async fn every_failed_attempt_of_a_step_is_logged_once() {
    let lines = logged(Some(RetryPolicy::fixed(3, Duration::from_secs(5)))).await;
    let expected = [
        "Step `call` of test.down/k failed at attempt 1 and is tried again in PT5S: connection refused",
        "Step `call` of test.down/k failed at attempt 2 and is tried again in PT5S: connection refused",
        "Step `call` of test.down/k failed at attempt 3 for good: connection refused",
        "The flow run test.down/k failed at step `call`: connection refused",
    ];
    assert_eq!(lines.len(), expected.len(), "{lines:#?}");
    for (line, text) in lines.iter().zip(expected) {
        assert!(line.contains("WARN") && line.contains(text), "{line}");
    }

    let lines = logged(None).await;
    let (turns, step): (Vec<_>, Vec<_>) = lines.iter().partition(|line| line.contains("turn failed, retried"));
    assert_eq!((turns.len(), step.len()), (6, 2), "six turns that failed, the last attempt and the run: {lines:#?}");
    assert!(step[0].contains("Step `call`") && step[1].contains("The flow run"), "{lines:#?}");
}
