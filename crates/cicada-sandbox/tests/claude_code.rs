//! The Claude Code harness on a script that stands in for `claude`: it keeps its arguments and stdin in the run's
//! folder, then prints a recorded stream (`tests/recordings`, see its README) or what a test gives it.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use cicada_sandbox::{
    AgentEvent, ClaudeCode, DeltaOf, EventBody, Harness, HarnessEnd, HarnessError, Recorder, Role, RunContext, Stream,
};
use serde_json::json;

const HARNESS_ARGS: [&str; 5] = ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"];

/// A run folder with a script `claude` in a folder beside it that runs `body` after keeping its arguments and stdin.
struct Fake {
    _root: tempfile::TempDir,
    program: PathBuf,
    dir: PathBuf,
    recording: Option<PathBuf>,
}

impl Fake {
    fn new(body: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        let dir = root.path().join("work");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let program = bin.join("claude");
        std::fs::write(&program, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > args.txt\ncat > prompt.txt\n{body}\n"))
            .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Fake { _root: root, program, dir, recording: None }
    }

    /// A fake that prints a recording, named to it in `RECORDING`, and exits with `code`.
    fn playing(recording: &str, code: i32) -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/recordings").join(recording);
        assert!(path.exists(), "{}", path.display());
        Fake { recording: Some(path), ..Fake::new(&format!("cat \"$RECORDING\"\nexit {code}")) }
    }

    async fn run(&self, harness: ClaudeCode, prompt: &str) -> (Result<HarnessEnd, HarnessError>, Vec<AgentEvent>) {
        let mut ctx = RunContext::new(&self.dir, prompt);
        if let Some(recording) = &self.recording {
            ctx = ctx.env("RECORDING", recording.to_str().unwrap());
        }
        let mut recorder = Recorder::new();
        let end = harness.program(self.program.to_str().unwrap()).run(&ctx, &mut recorder).await;
        (end, recorder.into_events())
    }

    fn args(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("args.txt")).unwrap().lines().map(str::to_owned).collect()
    }

    fn prompt(&self) -> String {
        std::fs::read_to_string(self.dir.join("prompt.txt")).unwrap()
    }
}

fn bodies(events: &[AgentEvent]) -> Vec<EventBody> {
    events.iter().map(|event| event.body.clone()).collect()
}

const PROMPT: &str = "Read the file notes.txt and answer in one short sentence: when is the deploy window?";
const SESSION: &str = "e5352e55-3ef4-4ec6-9126-0e496d25c9da";

#[tokio::test]
async fn a_recorded_run_that_reads_a_file() {
    let fake = Fake::playing("read-a-file.jsonl", 0);
    let (end, events) = fake.run(ClaudeCode::new(), PROMPT).await;
    let end = end.unwrap();
    assert_eq!(fake.args(), HARNESS_ARGS);
    assert_eq!(fake.prompt(), PROMPT);

    let delta = |text: &str| EventBody::Delta { text: text.into(), of: DeltaOf::Message };
    let usage = cicada_sandbox::Usage {
        input_tokens: 4,
        output_tokens: 102,
        cache_read_tokens: 31880,
        cache_write_tokens: 7983,
        cost_usd: Some(0.0019668),
    };
    let ended = EventBody::Ended {
        exit_code: Some(0),
        reason: Some("success".into()),
        session: Some(SESSION.into()),
        model: Some("claude-haiku-5-5".into()),
    };
    assert_eq!(
        bodies(&events),
        [
            EventBody::Started { program: "claudeCode".into() },
            EventBody::ToolCall { name: "Read".into(), input: json!({"file_path": "/work/notes.txt"}) },
            EventBody::ToolResult { output: json!("1\tThe deploy window is Tuesday at 14:00.\n2\t"), is_error: false },
            delta("The deploy window is T"),
            delta("uesd"),
            delta("ays at 14:00."),
            EventBody::Message { role: Role::Assistant, text: "The deploy window is Tuesdays at 14:00.".into() },
            EventBody::Usage(usage.clone()),
            ended,
        ]
    );
    let items: Vec<Option<&str>> = events.iter().map(|event| event.item.as_deref()).collect();
    let (tool, answer) = (Some("toolu_01AaNqy38xz18Vs2hVXzidiJ"), Some("msg_011ChwZxifHwc9qRtQqCCacP"));
    assert_eq!(items, [None, tool, tool, answer, answer, answer, answer, None, None]);
    assert!(events.iter().all(|event| event.parent.is_none()));
    assert_eq!(events.iter().map(|event| event.seq).collect::<Vec<_>>(), (1..=9).collect::<Vec<_>>());
    assert_eq!(
        end,
        HarnessEnd {
            exit_code: Some(0),
            session: Some(SESSION.into()),
            model: Some("claude-haiku-5-5".into()),
            usage: Some(usage),
            reason: Some("success".into()),
        }
    );
}

#[tokio::test]
async fn a_recorded_run_stopped_by_its_turns() {
    let fake = Fake::playing("max-turns.jsonl", 1);
    let (end, events) = fake.run(ClaudeCode::new().model("haiku").max_turns(1), PROMPT).await;
    let end = end.unwrap();
    assert_eq!(fake.args()[..5], HARNESS_ARGS);
    assert_eq!(fake.args()[5..], ["--model", "haiku", "--max-turns", "1"]);
    let kinds: Vec<_> = bodies(&events)
        .iter()
        .map(|body| serde_json::to_value(body).unwrap()["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["started", "toolCall", "toolResult", "usage", "ended"]);
    let EventBody::Ended { exit_code, reason, session, .. } = &events.last().unwrap().body else { unreachable!() };
    assert_eq!((*exit_code, reason.as_deref()), (Some(1), Some("error_max_turns")));
    assert_eq!(session.as_deref(), Some("9495feaa-6f9e-41c1-87b3-90e920525155"));
    assert_eq!((end.exit_code, end.reason.as_deref()), (Some(1), Some("error_max_turns")));
}

#[tokio::test]
async fn a_program_that_exits_before_its_first_line() {
    let fake = Fake::new("echo 'bad flag' >&2\nexit 1");
    let (end, events) = fake.run(ClaudeCode::new(), PROMPT).await;
    assert_eq!(
        bodies(&events),
        [
            EventBody::Started { program: "claudeCode".into() },
            EventBody::Progress { text: "bad flag".into(), stream: Stream::Err },
            EventBody::Ended { exit_code: Some(1), reason: None, session: None, model: None },
        ]
    );
    assert_eq!(end.unwrap(), HarnessEnd { exit_code: Some(1), ..HarnessEnd::default() });
}

#[tokio::test]
async fn a_prompt_that_looks_like_an_option_goes_on_stdin() {
    let fake = Fake::new("exit 0");
    let (end, _events) = fake.run(ClaudeCode::new(), "--version").await;
    end.unwrap();
    assert_eq!(fake.prompt(), "--version");
    assert_eq!(fake.args(), HARNESS_ARGS);
}

#[tokio::test]
async fn unknown_lines_give_nothing_and_lines_that_are_not_json_give_progress() {
    let fake = Fake::new("echo '{\"type\":\"plan\",\"entries\":[]}'\necho 'not json'");
    let (end, events) = fake.run(ClaudeCode::new(), PROMPT).await;
    end.unwrap();
    assert_eq!(
        bodies(&events)[1..],
        [
            EventBody::Progress { text: "not json".into(), stream: Stream::Out },
            EventBody::Ended { exit_code: Some(0), reason: None, session: None, model: None },
        ]
    );
}

#[tokio::test]
async fn a_program_that_cannot_start_emits_nothing() {
    let mut recorder = Recorder::new();
    let dir = tempfile::tempdir().unwrap();
    let harness = ClaudeCode::new().program("/nonexistent/claude");
    let end = harness.run(&RunContext::new(dir.path(), PROMPT), &mut recorder).await;
    assert!(matches!(end, Err(HarnessError::Start { .. })), "{end:?}");
    assert!(recorder.events().is_empty());
}
