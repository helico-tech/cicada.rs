//! What a flow run logs when it fails and when it is retried (ADR 0113): the turn that ends it succeeds, so no log of
//! failed turns shows it. In a test binary of its own, with one test, as tracing-core caches per process whether a line
//! is wanted.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::prelude::*;
use cicada_actors::{Cleanup, Flow, FlowActor, FlowMsg, FlowOutcome, FlowRun, Step, Target};
use cicada_test::TestActors;

/// Fails as its input says: at a step, tried twice, in its own code, or in both and then in its cleanup.
struct Doomed;

impl Flow for Doomed {
    const TYPE: &'static str = "test.doomed";
    type Input = String;
    type Output = ();

    fn retry() -> RetryPolicy {
        RetryPolicy::new(2, Backoff::fixed(Duration::from_secs(1)).unwrap()).unwrap()
    }

    async fn run(&self, step: &mut Step, how: String) -> HandlerResult {
        if how == "code" {
            return Err(HandlerError::permanent("a bug"));
        }
        step.run("ship", |_key| async { Err(HandlerError::msg("no\n  carrier")) }).await
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, how: String) -> HandlerResult {
        if how != "cleanup" {
            return Ok(());
        }
        cleanup.run("undo", |_key| async { Err(HandlerError::permanent("no undo")) }).await
    }
}

/// Waits for a doomed run and fails with it.
struct Caller;

impl Flow for Caller {
    const TYPE: &'static str = "test.caller";
    type Input = String;
    type Output = ();

    async fn run(&self, step: &mut Step, how: String) -> HandlerResult {
        let run = FlowRun::<Doomed>::named(format!("of-{how}"));
        let initial = FlowRun::<Doomed>::initial(how);
        let doomed = step.request_flow::<Doomed>("doomed", Target::child(&run, &initial)).await?;
        match step.wait("ended", &doomed).await? {
            FlowOutcome::FlowDone { .. } => Ok(()),
            end => Err(HandlerError::permanent(format!("{end:?}"))),
        }
    }
}

/// What the subscriber wrote.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// The lines since the last look.
    fn lines(&self) -> Vec<String> {
        let log = String::from_utf8(std::mem::take(&mut *self.0.lock().unwrap())).unwrap();
        log.lines().map(|line| line.trim().to_owned()).collect()
    }
}

#[tokio::test(start_paused = true)]
async fn a_failure_and_a_retry_are_one_line_each_with_the_step() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_max_level(tracing::Level::INFO)
        .without_time()
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let test = TestActors::builder()
        .with(|node| node.host(FlowActor::new(Doomed)).host(FlowActor::new(Caller)))
        .build()
        .await
        .unwrap();
    log.lines();
    let warn = |line: &str| format!("WARN cicada_actors::flow: {line}");
    let end = async |how: &str| {
        FlowRun::<Doomed>::named(how).start(test.system(), how.to_owned()).await.unwrap();
        test.advance_time_by(Duration::from_secs(60)).await;
        let lines = log.lines();
        // That of the step's last attempt is one line too, whatever the reason.
        let step = warn(&format!("Step `ship` of test.doomed/{how} failed at attempt 2 for good: no carrier"));
        assert_eq!(lines.contains(&step), how != "code", "{lines:?}");
        lines.into_iter().filter(|line| line.contains("The ")).collect::<Vec<_>>()
    };
    assert_eq!(end("step").await, [warn("The flow run test.doomed/step failed at step `ship`: no carrier")]);
    assert_eq!(end("code").await, [warn("The flow run test.doomed/code failed: a bug")]);
    assert_eq!(
        end("cleanup").await,
        [
            warn("The flow run test.doomed/cleanup failed at step `ship`: no carrier"),
            warn("The cleanup of the flow run test.doomed/cleanup failed at step `undo`: no undo"),
        ]
    );

    let retry = async |how: &str| {
        test.send(&FlowRun::<Doomed>::named(how), FlowMsg::Retry).await;
        test.system().run_due_turns(1).await.unwrap();
        log.lines()
    };
    let info = |line: &str| format!("INFO cicada_actors::flow: {line}");
    assert_eq!(retry("step").await, [info("The flow run test.doomed/step goes on at step `ship`, retry 1")]);
    assert_eq!(
        retry("code").await,
        [info("The flow run test.doomed/code goes on after its last saved entry, retry 1")]
    );

    // A run that failed with another one goes back to its wait, and then asks that one.
    let caller = FlowRun::<Caller>::named("c");
    caller.start(test.system(), "code".to_owned()).await.unwrap();
    test.run_until_idle().await;
    let failed = log.lines().into_iter().filter(|line| line.contains("test.caller/c failed at wait `ended`: ")).count();
    assert_eq!(failed, 1);
    test.send(&caller, FlowMsg::Retry).await;
    test.run_until_idle().await;
    let lines = log.lines();
    let went_on: Vec<&String> = lines.iter().filter(|line| line.contains("INFO cicada_actors::flow: ")).collect();
    assert_eq!(
        went_on,
        [
            &info("The flow run test.caller/c goes on at wait `ended`, retry 1"),
            &info("The flow run test.caller/c asks test.doomed/of-code to go on"),
            &info("The flow run test.doomed/of-code goes on after its last saved entry, retry 1"),
        ]
    );
}
