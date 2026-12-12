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

    /// The process id the script wrote to `name` in `dir`, by a write and a rename so that it is never read half
    /// written.
    fn pid(dir: &std::path::Path, name: &str) -> i32 {
        std::fs::read_to_string(dir.join(name)).unwrap().trim().parse().unwrap()
    }

    /// Waits until no process has the id `pid`, at most 5 s, for the reaper of an orphan to collect it.
    async fn assert_gone(pid: i32) {
        use nix::sys::signal::kill;
        use nix::unistd::Pid;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while kill(Pid::from_raw(pid), None) != Err(nix::errno::Errno::ESRCH) {
            assert!(std::time::Instant::now() < deadline, "process {pid} still runs");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Writes the shell's id to `sh.pid` and starts `sleep 30` in the background with its id in `sleep.pid`.
    const SH_AND_SLEEP: &str =
        "echo $$ > sh.tmp; mv sh.tmp sh.pid; sleep 30 & echo $! > sleep.tmp; mv sleep.tmp sleep.pid;";

    #[tokio::test]
    async fn a_failed_emit_kills_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let harness = Command::new(["sh", "-c", &format!("{SH_AND_SLEEP} echo first; wait; touch survived")]);
        let started = std::time::Instant::now();
        let end = harness.run(&RunContext::new(dir.path(), ""), &mut Refuses(0)).await;
        assert!(matches!(end, Err(HarnessError::Sink(_))), "{end:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_gone(pid(dir.path(), "sh.pid")).await;
        assert_gone(pid(dir.path(), "sleep.pid")).await;
        assert!(!dir.path().join("survived").exists(), "the program ran on");
    }

    #[tokio::test]
    async fn a_background_process_is_killed_after_a_normal_exit() {
        let script = "sleep 30 >/dev/null 2>&1 & echo $! > sleep.tmp; mv sleep.tmp sleep.pid";
        let (end, _events, dir) = run(&["sh", "-c", script], "").await;
        assert_eq!(end.unwrap().exit_code, Some(0));
        assert_gone(pid(dir.path(), "sleep.pid")).await;
    }

    #[tokio::test]
    async fn dropping_the_run_kills_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let harness = Command::new(["sh", "-c", &format!("{SH_AND_SLEEP} wait; touch survived")]);
        let ctx = RunContext::new(dir.path(), "");
        let mut recorder = Recorder::new();
        let started = dir.path().join("sleep.pid");
        tokio::select! {
            _ = harness.run(&ctx, &mut recorder) => panic!("the program ended by itself"),
            _ = async { while !started.exists() { tokio::time::sleep(Duration::from_millis(10)).await } } => {}
        }
        assert_gone(pid(dir.path(), "sh.pid")).await;
        assert_gone(pid(dir.path(), "sleep.pid")).await;
        assert!(!dir.path().join("survived").exists(), "the program ran on");
    }

    #[tokio::test]
    async fn a_program_that_reads_stdin_after_its_output_gets_the_whole_prompt() {
        let dir = tempfile::tempdir().unwrap();
        // Larger than a pipe's buffer, so the write is still going when the output ends.
        let prompt = "a prompt line\n".repeat(100_000);
        let harness = Command::new(["sh", "-c", "exec >/dev/null 2>&1; cat > prompt.txt"]);
        let mut recorder = Recorder::new();
        let end = tokio::time::timeout(
            Duration::from_secs(20),
            harness.run(&RunContext::new(dir.path(), prompt.as_str()), &mut recorder),
        )
        .await
        .expect("the run hangs");
        assert_eq!(end.unwrap().exit_code, Some(0));
        assert_eq!(std::fs::read_to_string(dir.path().join("prompt.txt")).unwrap(), prompt);
    }

    #[tokio::test]
    async fn a_program_that_exits_without_reading_while_a_child_holds_stdin_ends_the_run() {
        let dir = tempfile::tempdir().unwrap();
        // Larger than a pipe's buffer: the write waits for a reader that never reads.
        let prompt = "a prompt line\n".repeat(100_000);
        let script = "exec 3<&0; sleep 30 <&3 >/dev/null 2>&1 & echo $! > sleep.tmp; mv sleep.tmp sleep.pid; exit 0";
        let mut recorder = Recorder::new();
        let end = tokio::time::timeout(
            Duration::from_secs(10),
            Command::new(["sh", "-c", script]).run(&RunContext::new(dir.path(), prompt.as_str()), &mut recorder),
        )
        .await
        .expect("the run hangs");
        assert_eq!(end.unwrap().exit_code, Some(0));
        assert_gone(pid(dir.path(), "sleep.pid")).await;
    }

    #[tokio::test]
    async fn a_child_that_holds_stdout_is_killed_when_the_program_exits() {
        let dir = tempfile::tempdir().unwrap();
        let script = "sleep 30 & echo $! > sleep.tmp; mv sleep.tmp sleep.pid; echo left";
        let mut recorder = Recorder::new();
        let end = tokio::time::timeout(
            Duration::from_secs(10),
            Command::new(["sh", "-c", script]).run(&RunContext::new(dir.path(), ""), &mut recorder),
        )
        .await
        .expect("the run waits for the child");
        assert_eq!(end.unwrap().exit_code, Some(0));
        assert!(recorder.events().iter().any(|event| event.body == progress("left", Stream::Out)));
        assert_gone(pid(dir.path(), "sleep.pid")).await;
    }
}
