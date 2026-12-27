//! The run's file, `/in/run.json`, and how the runner's run ended, `/out/end.json`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Usage;

/// What one run of `cicada-sandbox run` does, as the node writes it to `/in/run.json`: the harness, the prompt, and
/// optionally a Git commit to check out into `/work` and the schema of `/out/result.json`. Paths are those of the
/// container; the file holds no secret.
///
/// The runner refuses another `format` and a field it does not know. A later version that adds an optional field
/// keeps `format` 1, and the node leaves an unset optional field out, so an older image fails only on a run that uses
/// something new.
///
/// ```
/// use cicada_sandbox::{HarnessSpec, RunFile};
///
/// let file = RunFile::parse(r#"{"format": 1, "harness": {"kind": "claudeCode", "model": "claude-sonnet-5-5",
///     "maxTurns": 40}, "prompt": "Fix the failing test", "checkout": {"from": "/mnt/repo", "commit": "4f2a"},
///     "outputSchema": {"type": "object", "required": ["summary"]}}"#).unwrap();
/// assert!(matches!(file.harness, HarnessSpec::ClaudeCode { max_turns: Some(40), .. }));
///
/// let error = RunFile::parse(r#"{"format": 1, "harness": {"kind": "command", "argv": ["true"]}, "prompt": "",
///     "egress": []}"#).unwrap_err();
/// assert!(error.contains("egress"), "{error}");
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct RunFile {
    /// The file's format, [`RunFile::FORMAT`].
    pub format: u32,
    /// The agent program to run.
    pub harness: HarnessSpec,
    /// The prompt, written to the program's stdin.
    pub prompt: String,
    /// The Git commit to check out into the work folder; without it the work folder stays empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<Checkout>,
    /// The JSON Schema (draft 2020-12) that `/out/result.json` must match; without it the result is not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// Whether, and how large, the runner gives back the changes in the work folder as one patch against the
    /// checked-out commit (ADR 0105); only with a checkout, else the run ends `badInput`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Changes>,
    /// The run's door, its only route to the LLM: the runner waits for it before the program starts, and Claude Code
    /// talks to the LLM through it with the run token as its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door: Option<DoorAccess>,
    /// Whether the thoughts of Claude Code are kept, the default. Written only when false: the runner then leaves them
    /// out of its events and of the copy of the session. A runner older than 0.43.0 refuses a run file that names it.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub keep_thoughts: bool,
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

impl RunFile {
    /// The only format this version reads and writes.
    pub const FORMAT: u32 = 1;

    /// A run of `harness` with `prompt`, without a checkout or an output schema.
    pub fn new(harness: HarnessSpec, prompt: impl Into<String>) -> Self {
        RunFile {
            format: RunFile::FORMAT,
            harness,
            prompt: prompt.into(),
            checkout: None,
            output_schema: None,
            changes: None,
            door: None,
            keep_thoughts: true,
        }
    }

    /// Checks out `commit` of the repository mounted at `from`.
    pub fn checkout(mut self, from: impl Into<PathBuf>, commit: impl Into<String>) -> Self {
        self.checkout = Some(Checkout { from: from.into(), commit: commit.into() });
        self
    }

    /// Sets the schema of the result.
    pub fn output_schema(mut self, schema: Value) -> Self {
        self.output_schema = Some(schema);
        self
    }

    /// Asks for the changes in the work folder, as a patch of at most `max_bytes`.
    pub fn changes(mut self, max_bytes: u64) -> Self {
        self.changes = Some(Changes { max_bytes });
        self
    }

    /// Names the run's door at `url`, `http://<host>:<port>`, with the run token `token`.
    pub fn door(mut self, url: impl Into<String>, token: impl Into<String>) -> Self {
        self.door = Some(DoorAccess::new(url, token));
        self
    }

    /// Keeps no thoughts of Claude Code.
    pub fn without_thoughts(mut self) -> Self {
        self.keep_thoughts = false;
        self
    }

    /// Reads a run's file: `Err` with why, when it is not JSON, has another `format`, or has a field this version
    /// does not know or a field of the wrong type.
    pub fn parse(text: &str) -> Result<RunFile, String> {
        let value: Value = serde_json::from_str(text).map_err(|error| format!("run.json is not JSON: {error}"))?;
        match value.get("format") {
            Some(Value::Number(format)) if format.as_u64() == Some(u64::from(RunFile::FORMAT)) => {}
            Some(format) => {
                return Err(format!("run.json has format {format}; this runner reads format {}", RunFile::FORMAT));
            }
            None => return Err("run.json has no format".to_owned()),
        }
        serde_json::from_value(value).map_err(|error| format!("run.json does not match format 1: {error}"))
    }
}

/// The agent program of a run, tagged `kind` with the names [`crate::Harness::name`] gives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub enum HarnessSpec {
    /// Claude Code ([`crate::ClaudeCode`]).
    ClaudeCode {
        /// The model, as `--model` takes it; Claude Code's own default without it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The most turns; no limit without it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_turns: Option<u32>,
        /// The effort, as `--effort` takes it; Claude Code's own default without it. A runner older than 0.39.0
        /// refuses a run file that names it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<Effort>,
        /// The models besides `model` that the run's door lets through, for its subagents. The runner points each
        /// model name of Claude Code (`opus`, `sonnet`, `haiku`, `fable`) at the first of `model` and these whose ID
        /// has that name, else at `model`. A runner older than 0.43.0 refuses a run file that names any.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        models: Vec<String>,
    },
    /// Any program ([`crate::Command`]).
    Command {
        /// The program and its arguments.
        argv: Vec<String>,
    },
}

/// How much effort Claude Code spends on a turn, as its `--effort` takes it and sends it in the API's
/// `output_config.effort`: a higher level thinks longer and uses more tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Effort {
    /// `low`.
    Low,
    /// `medium`, Claude Code's default on Claude Opus 5.5.
    Medium,
    /// `high`.
    High,
    /// `xhigh`.
    Xhigh,
    /// `max`.
    Max,
}

impl Effort {
    /// The level's name, as `--effort` takes it and the run file writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// The Git commit a run checks out into its work folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Checkout {
    /// The repository's folder, a read-only mount the runner clones from and never changes.
    pub from: PathBuf,
    /// The commit to check out, detached.
    pub commit: String,
}

/// The changes a run asks for: one patch of the work folder against the checked-out commit, in
/// `/out/changes/changes.patch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Changes {
    /// The most bytes of the patch; a larger one is not kept, and the step says `tooLarge`.
    pub max_bytes: u64,
}

/// The door of a run, as the agent reaches it on the run's network: its URL and the run token. The token opens only
/// this run's door, which swaps in the real key, so the run's file still holds no secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct DoorAccess {
    /// The door's URL, `http://<host>:<port>` with no path, such as `http://door:8080`; another is `badInput`.
    pub url: String,
    /// The run token, which the door takes as the key of each request.
    pub token: String,
}

impl DoorAccess {
    /// The door at `url` with the run token `token`.
    pub fn new(url: impl Into<String>, token: impl Into<String>) -> Self {
        DoorAccess { url: url.into(), token: token.into() }
    }

    /// The door's `<host>:<port>`, when its URL is exactly `http://<host>:<port>`: no other scheme, user, path, query
    /// or fragment, the port written out, and the host spelled as a URL spells it, lower case.
    ///
    /// ```
    /// use cicada_sandbox::DoorAccess;
    ///
    /// assert_eq!(DoorAccess::new("http://door:8080", "t").authority().unwrap(), "door:8080");
    /// for url in ["https://door:8080", "http://door:8080/v1", "http://door:8080/", "http://door", "door:8080"] {
    ///     assert!(DoorAccess::new(url, "t").authority().is_err(), "{url}");
    /// }
    /// ```
    pub fn authority(&self) -> Result<&str, String> {
        let bad = || format!("the door's URL {:?} is not http://<host>:<port>", self.url);
        let url = url::Url::parse(&self.url).map_err(|_| bad())?;
        let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else { return Err(bad()) };
        if url.scheme() != "http" || self.url != format!("http://{host}:{port}") {
            return Err(bad());
        }
        Ok(&self.url["http://".len()..])
    }
}

/// How the runner's run ended, as `/out/end.json` holds it: written last, over anything the agent wrote there.
///
/// ```
/// use cicada_sandbox::{Outcome, RunnerEnd};
///
/// let end: RunnerEnd = serde_json::from_str(r#"{"outcome": "programFailed", "exitCode": 1, "lastSeq": 4,
///     "message": "the program exited with code 1"}"#).unwrap();
/// assert_eq!(end.outcome, Outcome::ProgramFailed);
/// assert_eq!(end.outcome.exit_code(), 3);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunnerEnd {
    /// How the run ended.
    pub outcome: Outcome,
    /// The program's exit code; none when it did not start, or a signal ended it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Why the program ended, in its own words, such as `success` or `error_max_turns`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The program's session id; its file is `/out/session/<session>.jsonl`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The model the program used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The run's usage, when the program reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// The `seq` of the last event in `/out/transcript.jsonl`; none when it holds none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seq: Option<u64>,
    /// What went wrong, for every outcome but `completed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The step of the changes, when the run file asks for them and the program ended by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<ChangesEnd>,
}

impl RunnerEnd {
    /// An end with `outcome` and nothing else.
    pub fn new(outcome: Outcome) -> Self {
        RunnerEnd {
            outcome,
            exit_code: None,
            reason: None,
            session: None,
            model: None,
            usage: None,
            last_seq: None,
            message: None,
            changes: None,
        }
    }

    /// Sets the message.
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }
}

/// How the step of the changes ended, in `end.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ChangesEnd {
    /// The full id of the checked-out commit, which the patch applies to.
    pub base: String,
    /// What the runner wrote to `/out/changes/`.
    pub patch: PatchState,
    /// Why the step failed, cut at 1 KiB; the patch is then `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ChangesEnd {
    /// The step against `base` that left `patch`, without an error.
    pub fn new(base: impl Into<String>, patch: PatchState) -> Self {
        ChangesEnd { base: base.into(), patch, error: None }
    }
}

/// What the step of the changes wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum PatchState {
    /// `/out/changes/changes.patch` holds the changes.
    Written,
    /// Nothing changed, or the step failed: no `/out/changes/`.
    None,
    /// The patch was over the run file's `maxBytes` and is not kept: no `/out/changes/`.
    TooLarge,
}

/// How a run ended. When several apply, the first in this order wins: `stopped`, `badInput`, `programFailed`,
/// `invalidOutput`, `completed`; `runnerFailed` is the runner's own failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Outcome {
    /// The program exited 0 and, with a schema, wrote a result that matches it. Exit code 0.
    Completed,
    /// The run's file, its inputs, its folders, its schema or its checkout are not usable; the program did not start.
    /// Exit code 2.
    BadInput,
    /// The program could not start, failed, exited with another code than 0, was ended by a signal, or ended with a
    /// reason other than `success`. Exit code 3.
    ProgramFailed,
    /// With a schema, `/out/result.json` is missing, not JSON, or does not match it. Exit code 4.
    InvalidOutput,
    /// The runner got SIGTERM. Exit code 5.
    Stopped,
    /// The runner's own I/O failed, it panicked, or the run's door did not answer `GET /ready` with `204` within 5
    /// minutes; the cause is on stderr. Exit code 6.
    RunnerFailed,
}

impl Outcome {
    /// The runner's exit code for this outcome.
    pub fn exit_code(self) -> i32 {
        match self {
            Outcome::Completed => 0,
            Outcome::BadInput => 2,
            Outcome::ProgramFailed => 3,
            Outcome::InvalidOutput => 4,
            Outcome::Stopped => 5,
            Outcome::RunnerFailed => 6,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn claude_code(max_turns: Option<u32>, effort: Option<Effort>, models: &[&str]) -> HarnessSpec {
        HarnessSpec::ClaudeCode {
            model: None,
            max_turns,
            effort,
            models: models.iter().copied().map(str::to_owned).collect(),
        }
    }

    /// Scenario: What a run does not use is not named, so an older runner still reads its file; what it uses is, so
    /// such a runner refuses it.
    #[test]
    fn the_models_and_the_choice_to_keep_no_thoughts_are_named_only_when_used() {
        let plain = RunFile::new(claude_code(None, None, &[]), "go");
        assert!(plain.keep_thoughts);
        let json = serde_json::to_string(&plain).unwrap();
        assert!(!json.contains("models") && !json.contains("keepThoughts"), "{json}");
        let file = RunFile::new(claude_code(None, None, &["claude-haiku-5-5"]), "go").without_thoughts();
        let json = serde_json::to_value(&file).unwrap();
        assert_eq!(json["harness"], json!({"kind": "claudeCode", "models": ["claude-haiku-5-5"]}));
        assert_eq!(json["keepThoughts"], false);
        assert_eq!(RunFile::parse(&json.to_string()).unwrap(), file);
    }

    #[test]
    fn a_run_file_round_trips_and_leaves_unset_fields_out() {
        let file = RunFile::new(HarnessSpec::Command { argv: vec!["true".into()] }, "go");
        assert_eq!(
            serde_json::to_value(&file).unwrap(),
            json!({"format": 1, "harness": {"kind": "command", "argv": ["true"]}, "prompt": "go"})
        );
        let file = RunFile::new(claude_code(Some(3), None, &[]), "go")
            .checkout("/mnt/repo", "4f2a")
            .output_schema(json!({"type": "object"}))
            .changes(1024)
            .door("http://door:8080", "run-token");
        let json = serde_json::to_string(&file).unwrap();
        assert_eq!(RunFile::parse(&json).unwrap(), file);
        assert!(json.contains(r#""harness":{"kind":"claudeCode","maxTurns":3}"#), "{json}");
        assert!(json.contains(r#""changes":{"maxBytes":1024}"#), "{json}");
        assert!(json.contains(r#""door":{"url":"http://door:8080","token":"run-token"}"#), "{json}");
        let error = RunFile::parse(&json.replace(r#""token":"run-token""#, r#""token":"t","key":"k""#)).unwrap_err();
        assert!(error.contains("key"), "{error}");
        let error = RunFile::parse(&json.replace(r#""maxBytes":1024"#, r#""maxBytes":1,"bundle":true"#)).unwrap_err();
        assert!(error.contains("bundle"), "{error}");
    }

    #[test]
    fn a_claude_code_harness_names_its_effort_in_lowercase() {
        for (effort, name) in [
            (Effort::Low, "low"),
            (Effort::Medium, "medium"),
            (Effort::High, "high"),
            (Effort::Xhigh, "xhigh"),
            (Effort::Max, "max"),
        ] {
            let harness = claude_code(None, Some(effort), &[]);
            assert_eq!(serde_json::to_value(&harness).unwrap(), json!({"kind": "claudeCode", "effort": name}));
            assert_eq!(effort.as_str(), name);
        }
        let error =
            RunFile::parse(r#"{"format": 1, "harness": {"kind": "claudeCode", "effort": "High"}, "prompt": ""}"#)
                .unwrap_err();
        assert!(error.contains("High"), "{error}");
    }

    #[test]
    fn another_format_is_refused_before_its_fields_are_read() {
        let error = RunFile::parse(r#"{"format": 2, "harness": {"kind": "door"}, "egress": []}"#).unwrap_err();
        assert!(error.contains("format 2"), "{error}");
        assert!(RunFile::parse(r#"{"format": "1"}"#).unwrap_err().contains("format \"1\""));
        assert!(RunFile::parse(r#"{"prompt": ""}"#).unwrap_err().contains("no format"));
        assert!(RunFile::parse("[1]").unwrap_err().contains("no format"));
        assert!(RunFile::parse("{").unwrap_err().contains("not JSON"));
    }

    #[test]
    fn unknown_fields_are_refused_also_in_the_harness_and_the_checkout() {
        let file = |harness: &str, checkout: &str| {
            format!(r#"{{"format": 1, "harness": {harness}, "prompt": "", "checkout": {checkout}}}"#)
        };
        let checkout = r#"{"from": "/mnt/repo", "commit": "4f2a"}"#;
        RunFile::parse(&file(r#"{"kind": "command", "argv": []}"#, checkout)).unwrap();
        let error = RunFile::parse(&file(r#"{"kind": "command", "argv": [], "env": {}}"#, checkout)).unwrap_err();
        assert!(error.contains("env"), "{error}");
        let error = RunFile::parse(&file(r#"{"kind": "codex"}"#, checkout)).unwrap_err();
        assert!(error.contains("codex"), "{error}");
        let error =
            RunFile::parse(&file(r#"{"kind": "command", "argv": []}"#, r#"{"from": "/r", "commit": "a", "depth": 1}"#))
                .unwrap_err();
        assert!(error.contains("depth"), "{error}");
    }

    #[test]
    fn an_end_leaves_unset_fields_out() {
        let end = RunnerEnd { exit_code: Some(0), last_seq: Some(9), ..RunnerEnd::new(Outcome::Completed) };
        assert_eq!(serde_json::to_value(&end).unwrap(), json!({"outcome": "completed", "exitCode": 0, "lastSeq": 9}));
        let changes = RunnerEnd { changes: Some(ChangesEnd::new("4f2a", PatchState::TooLarge)), ..end };
        assert_eq!(serde_json::to_value(&changes).unwrap()["changes"], json!({"base": "4f2a", "patch": "tooLarge"}));
        let codes: Vec<i32> = [
            Outcome::Completed,
            Outcome::BadInput,
            Outcome::ProgramFailed,
            Outcome::InvalidOutput,
            Outcome::Stopped,
            Outcome::RunnerFailed,
        ]
        .map(Outcome::exit_code)
        .into();
        assert_eq!(codes, [0, 2, 3, 4, 5, 6]);
    }
}
