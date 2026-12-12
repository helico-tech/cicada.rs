//! The [`Command`] harness: any program, its output lines as `progress`.

use std::io;

use async_trait::async_trait;

use crate::harness::{Line, run_program};
use crate::{Draft, EventBody, EventSink, Harness, HarnessEnd, HarnessError, RunContext, Stream};

/// Runs a program as given, with the prompt on stdin, and emits `started {program: "command"}`, each stdout and
/// stderr line as `progress`, and `ended {exitCode}`. The lines of one stream keep their order; the two streams
/// interleave as read. A non-zero exit is not an error of the harness: it is in the [`HarnessEnd`].
///
/// ```no_run
/// # async fn run() -> Result<(), cicada_sandbox::HarnessError> {
/// use cicada_sandbox::{Command, Harness, Recorder, RunContext};
///
/// let harness = Command::new(["sh", "-c", "wc -w"]);
/// let mut recorder = Recorder::new();
/// let end = harness.run(&RunContext::new("/work", "count these words"), &mut recorder).await?;
/// assert_eq!(end.exit_code, Some(0));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The program and its arguments.
    pub argv: Vec<String>,
}

impl Command {
    /// A harness that runs `argv`: the program, then its arguments.
    pub fn new(argv: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Command { argv: argv.into_iter().map(Into::into).collect() }
    }
}

#[async_trait]
impl Harness for Command {
    fn name(&self) -> &'static str {
        "command"
    }

    async fn run(&self, ctx: &RunContext, events: &mut dyn EventSink) -> Result<HarnessEnd, HarnessError> {
        let Some((program, args)) = self.argv.split_first() else {
            let source = io::Error::new(io::ErrorKind::InvalidInput, "the argv is empty");
            return Err(HarnessError::Start { program: String::new(), source });
        };
        let exit_code = run_program(self.name(), program, args, ctx, events, |line, events| {
            let (text, stream) = match line {
                Line::Out(text) => (text, Stream::Out),
                Line::Err(text) => (text, Stream::Err),
            };
            events.emit(Draft::new(EventBody::Progress { text, stream }))
        })
        .await?;
        let end = HarnessEnd { exit_code, ..HarnessEnd::default() };
        events.emit(end.ended())?;
        Ok(end)
    }
}

// The tests run `sh`.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Duration;

    use crate::{AgentEvent, Recorder};

    fn bodies(events: &[AgentEvent]) -> Vec<EventBody> {
        events.iter().map(|event| event.body.clone()).collect()
    }

    fn progress(text: &str, stream: Stream) -> EventBody {
        EventBody::Progress { text: text.into(), stream }
    }

    fn ended(exit_code: Option<i32>) -> EventBody {
        EventBody::Ended { exit_code, reason: None, session: None, model: None }
    }

    async fn run(
        argv: &[&str],
        prompt: &str,
    ) -> (Result<HarnessEnd, HarnessError>, Vec<AgentEvent>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut recorder = Recorder::new();
        let end = Command::new(argv.iter().copied()).run(&RunContext::new(dir.path(), prompt), &mut recorder).await;
        (end, recorder.into_events(), dir)
    }

    #[tokio::test]
    async fn a_failing_command_reports_its_lines_and_exit_code() {
        let (end, events, _dir) = run(&["sh", "-c", "echo one; echo two >&2; exit 3"], "").await;
        assert_eq!(end.unwrap().exit_code, Some(3));
        let bodies = bodies(&events);
        assert_eq!(bodies.len(), 4, "{bodies:?}");
        assert_eq!(bodies[0], EventBody::Started { program: "command".into() });
        let lines = &bodies[1..3];
        assert!(lines.contains(&progress("one", Stream::Out)), "{lines:?}");
        assert!(lines.contains(&progress("two", Stream::Err)), "{lines:?}");
        assert_eq!(bodies[3], ended(Some(3)));
        assert_eq!(events.iter().map(|event| event.seq).collect::<Vec<_>>(), [1, 2, 3, 4]);
    }

    #[tokio::test]
    async fn a_program_that_does_not_exist_emits_nothing() {
        let (end, events, _dir) = run(&["/nonexistent/program"], "").await;
        assert!(matches!(end, Err(HarnessError::Start { ref program, .. }) if program == "/nonexistent/program"));
        assert!(events.is_empty(), "{events:?}");
    }

    #[tokio::test]
    async fn an_empty_argv_cannot_start() {
        let (end, events, _dir) = run(&[], "").await;
        assert!(matches!(end, Err(HarnessError::Start { .. })));
        assert!(events.is_empty());
    }

    #[tokio::test]
    async fn the_prompt_goes_on_stdin_and_the_program_runs_in_the_folder() {
        let (end, events, dir) =
            run(&["sh", "-c", "cat > prompt.txt; pwd; echo \"$#\""], "--version\nsecond line").await;
        assert_eq!(end.unwrap().exit_code, Some(0));
        assert_eq!(std::fs::read_to_string(dir.path().join("prompt.txt")).unwrap(), "--version\nsecond line");
        let pwd = std::fs::canonicalize(dir.path()).unwrap();
        assert_eq!(bodies(&events)[1..3], [progress(pwd.to_str().unwrap(), Stream::Out), progress("0", Stream::Out)],);
    }

    #[tokio::test]
    async fn lines_of_one_stream_keep_their_order_and_are_read_as_lossy_utf8() {
        let script = r"printf 'a\r\nb\n\nc'; printf '\377x\n' >&2";
        let (end, events, _dir) = run(&["sh", "-c", script], "").await;
        end.unwrap();
        let bodies = bodies(&events);
        let out: Vec<_> =
            bodies.iter().filter(|body| matches!(body, EventBody::Progress { stream: Stream::Out, .. })).collect();
        assert_eq!(
            out,
            [
                &progress("a", Stream::Out),
                &progress("b", Stream::Out),
                &progress("", Stream::Out),
                &progress("c", Stream::Out)
            ]
        );
        assert!(bodies.contains(&progress("\u{FFFD}x", Stream::Err)), "{bodies:?}");
    }

    #[tokio::test]
    async fn the_environment_is_added() {
        let dir = tempfile::tempdir().unwrap();
        let mut recorder = Recorder::new();
        let ctx = RunContext::new(dir.path(), "").env("SANDBOX_TEST", "yes");
        Command::new(["sh", "-c", "echo \"$SANDBOX_TEST\""]).run(&ctx, &mut recorder).await.unwrap();
        assert_eq!(recorder.events()[1].body, progress("yes", Stream::Out));
    }

    /// A sink that refuses every event after the first.
    struct Refuses(usize);

    impl EventSink for Refuses {
        fn emit(&mut self, _draft: Draft) -> Result<(), HarnessError> {
            self.0 += 1;
            if self.0 > 1 { Err(HarnessError::Sink("full".into())) } else { Ok(()) }
        }
    }

    #[tokio::test]
    async fn a_failed_emit_kills_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let harness = Command::new(["sh", "-c", "echo first; sleep 30; touch survived"]);
        let started = std::time::Instant::now();
        let end = harness.run(&RunContext::new(dir.path(), ""), &mut Refuses(0)).await;
        assert!(matches!(end, Err(HarnessError::Sink(_))), "{end:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn dropping_the_run_kills_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let harness = Command::new(["sh", "-c", "touch started; sleep 1; touch survived"]);
        let ctx = RunContext::new(dir.path(), "");
        let mut recorder = Recorder::new();
        let started = dir.path().join("started");
        tokio::select! {
            _ = harness.run(&ctx, &mut recorder) => panic!("the program ended by itself"),
            _ = async { while !started.exists() { tokio::time::sleep(Duration::from_millis(10)).await } } => {}
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(!dir.path().join("survived").exists(), "the program ran on");
    }
}
