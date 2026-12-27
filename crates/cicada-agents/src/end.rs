//! How a run ended, [`RunEnd`], and how the run decides it from its container's end and the files of `/out`.

use std::time::Duration;

use cicada::prelude::JsonSchema;
use cicada_containers::{ContainerEnd, FailureKind, Outcome as ContainerOutcome, OutputError, OutputStore, StoredFile};
use cicada_sandbox::{ChangesEnd, Outcome as RunnerOutcome, PatchState as RunnerPatch, RunnerEnd};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::policy::Refusal;
use crate::spec::{MAX_SPEC_DEPTH, compile, depth_without_nul, one_line};
use crate::usage::{DoorCounts, LlmUsage, RunEgress, RunMcp};

/// The most bytes of a run's `/out/result.json`: 64 KiB.
pub const MAX_RESULT_BYTES: usize = 64 * 1024;

/// The most bytes of a run's `/out/end.json` the run reads: 64 KiB; a larger one is no runner's end.
pub const MAX_END_BYTES: usize = 64 * 1024;

/// The most bytes of a text a run takes from `/out/end.json` or from a policy: 1 KiB, cut at a character.
const MAX_TEXT_BYTES: usize = 1024;

/// The reads of `/out` before a store error answers `failed` with the reason `outputs`.
pub(crate) const READS: u32 = 3;

/// The pause between two reads of `/out`.
pub(crate) const READ_PAUSE: Duration = Duration::from_secs(1);

/// The runner's end file in the container.
const END_FILE: &str = "/out/end.json";

/// The runner's result file in the container.
const RESULT_FILE: &str = "/out/result.json";

/// The runner's patch of the changes in the container.
const PATCH_FILE: &str = "/out/changes/changes.patch";

/// How an agent run ended: its one answer, flat like a container's end, with the fields its outcome needs. A field that
/// is not set is left out of the JSON.
///
/// - `completed`: `result`, when the spec has an output schema;
/// - `refused`: `refusal`;
/// - `notStarted` and `failed`: `reason`, `message`, and, when the container ran or failed, `code`, `kind` (the
///   container's failure) and `logTail`; for a door that ended by itself (`door`), the door's;
/// - `invalidOutput`: `message`;
/// - every run whose container started: `outputs`, the output store's key of its `/out`, and from the runner's
///   `/out/end.json` `usage`, `session`, `model` and `lastSeq`;
/// - `notStarted` with `outputs` too, the key of the run's record (`/cicada/run.json`) for the host to delete: when the
///   container was not made (`container`), when the store could not answer the check (`outputsUnavailable`), and when
///   the store failed to remove the record of a run that ended before it asked for its container (`door` or `pool`);
/// - every end of a run that asked for its door, after it did: `doorOutputs`, the output store's key of the door's
///   `/out`;
/// - `completed`, `invalidOutput`, and `failed` with the reason `programFailed`, of a run that asks for changes:
///   `changes`, from the runner's `end.json` once it matched the container's exit;
/// - `budgetExceeded`: every field of the `failed` (`programFailed`) or `invalidOutput` end it replaces but `reason`;
/// - every run with a door whose `/out/usage.json` could be read: `llm`, what the door counted, `egress`, what its
///   proxy did, when it wrote that, and `mcp`, the calls of the run's tools of remote MCP servers, when it has some;
/// - every run with a door whose counts are missing, could not be read or are not its last, but for one that ended
///   `notStarted`: `countsIncomplete`.
///
/// A text taken from `end.json` loses its NUL characters and is cut at 1 KiB.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunEnd {
    /// How the run ended.
    pub outcome: RunOutcome,
    /// The result, checked on the node against the spec's output schema; only `completed`, and only with a schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// The rule the spec breaks; only `refused`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<Refusal>,
    /// The container's exit code, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i64>,
    /// Why the container failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<FailureKind>,
    /// Why the run did not start or failed; only `notStarted` and `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<EndReason>,
    /// What went wrong, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The tail of the container's output, as its end keeps it; for `notStarted` and `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_tail: Option<String>,
    /// The run's usage, when the program reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// The agent program's session id; its file is `/out/session/<session>.jsonl` in the outputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The model the program used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The output store's key of the run's `/out`: its container's name. On a `notStarted` end, the key that still
    /// holds the run's record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<String>,
    /// The output store's key of the run's door's `/out`, `<prefix>door-<id>` beside `outputs`: its `usage.json` and
    /// what its container actor keeps of it, as its log; for a host that deletes a run's outputs by its end. Set on
    /// every end of a run that asked for its door, after it did, `notStarted` (`container`) included; none for a run
    /// without a door or that ended before it asked for it. A run without an end, cancelled or failed for good, names
    /// neither key. When the containers' settings have an `output_retention`, it deletes both keys after the
    /// containers' removal; without one, both stay. One exception: a run cancelled after it asked for its door and
    /// before it asked for its container removes its own key, which holds only its record, in its cleanup's `forget`;
    /// only the door's key is then left. After a `noEnd` end, or when the door's own end did not come within 2 minutes
    /// of its stop, the door's container actor may still write there: a host that deletes the key at once can meet the
    /// door still writing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_outputs: Option<String>,
    /// The `seq` of the last event in `/out/transcript.jsonl`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seq: Option<u64>,
    /// The changes the run gave back, when its spec asks for them and the runner's end is trusted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<RunChanges>,
    /// What the run's door sent and spent, from its `/out/usage.json`; none for a run without a door, or whose door's
    /// usage could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm: Option<LlmUsage>,
    /// What the run's door's proxy did, from its `/out/usage.json`: the tunnels and the refused names; none for a run
    /// without a door, whose door's usage could not be read, or whose door had no egress host and was asked for no
    /// tunnel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress: Option<RunEgress>,
    /// The calls of the run's tools of remote MCP servers through its door, from its `/out/usage.json`; none for a run
    /// without a door, whose door's usage could not be read, or whose door was given no MCP server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<RunMcp>,
    /// Whether `llm`, `egress` and `mcp` can say less than what the run did: true when the run asked for a door, and
    /// the door's `/out/usage.json` is missing, could not be read, or is not its last one, as when the door was killed.
    /// Never for a run that ended `notStarted`, as its agent's program did not run. A door image older than 0.43.0
    /// never says which one is its last, so its runs are all marked. The usage then holds what the door had counted
    /// when it wrote it, if anything; what is missing is not estimated. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub counts_incomplete: bool,
}

/// The changes a run gave back (ADR 0105): one patch of `/work` against `base`, in the outputs as
/// `/out/changes/changes.patch`, which `git apply` applies to that commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunChanges {
    /// The full id of the checked-out commit.
    pub base: String,
    /// Where the patch is.
    pub patch: PatchState,
    /// Why the runner's step failed, cut at 1 KiB; the patch is then `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Where a run's patch is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum PatchState {
    /// In the output store, at `/out/changes/changes.patch`.
    Written,
    /// None: nothing changed, or the runner's step failed.
    None,
    /// Over its limit, a quarter of `outputBytes`, so not kept.
    TooLarge,
    /// The runner wrote it, but the output store does not hold it.
    Lost,
}

/// How an agent run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RunOutcome {
    /// The program exited 0 and, with an output schema, wrote a result that matches it.
    Completed,
    /// The policy refused the spec; nothing ran.
    Refused,
    /// The run did not start: the policy or the output store could not answer, a pool gave no permit or place, the
    /// door's key could not be read, or the container was not made.
    NotStarted,
    /// The container ran past the run's time limit and was stopped.
    TimedOut,
    /// With an output schema, the result is missing, not JSON, or does not match it, by the runner's check or the
    /// node's.
    InvalidOutput,
    /// The run failed; its `reason` says where.
    Failed,
    /// The container was stopped.
    Stopped,
    /// The run's door refused a request for the budget, and the program then failed or gave no valid result; the end
    /// has no `reason`, and its `llm` says what the door counted.
    BudgetExceeded,
}

/// Why a run did not start or failed, in [`RunEnd::reason`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum EndReason {
    /// `notStarted`: the policy could not answer now; the caller may retry the run.
    PolicyUnavailable,
    /// `notStarted`: the permit or placement pool gave no permit or place.
    Pool,
    /// `failed`: the container's end did not come within the time limit plus 90 minutes, as when its pinned node died.
    NoEnd,
    /// `failed`: `/out/end.json` is missing from the outputs, over 64 KiB, or not a runner's end.
    NoEndFile,
    /// `failed`: `/out/end.json` names an outcome whose exit code is not the container's: the agent wrote it, and the
    /// runner did not.
    EndMismatch,
    /// `failed`: the output store failed when the run read `/out`, three times.
    Outputs,
    /// `failed`: the runner refused its input.
    BadInput,
    /// `failed`: the agent program failed.
    ProgramFailed,
    /// `failed`: the runner itself failed.
    RunnerFailed,
    /// `notStarted` or `failed`: the container was not made, or the runtime ended it; its `kind` says how.
    Container,
    /// `notStarted`: the real key of the run's door could not be read: no secret store, no such secret, or the store's
    /// error; or `failed`: the door ended by itself, and its `code`, `kind`, `message` and `logTail` are the door's.
    Door,
    /// `notStarted`: the output store failed while the run checked its stored inputs or wrote its record
    /// (`/cicada/run.json`); the caller may retry the run.
    OutputsUnavailable,
}

/// The usage of a run, as the agent program reported it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Usage {
    /// Input tokens that were not read from or written to the cache.
    pub input_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Input tokens read from the cache.
    pub cache_read_tokens: u64,
    /// Input tokens written to the cache.
    pub cache_write_tokens: u64,
    /// The cost in US dollars, only when the program reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

impl From<&cicada_sandbox::Usage> for Usage {
    fn from(usage: &cicada_sandbox::Usage) -> Self {
        Usage {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_write_tokens,
            cost_usd: usage.cost_usd,
        }
    }
}

impl RunEnd {
    /// An end with `outcome` and nothing else.
    pub(crate) fn of(outcome: RunOutcome) -> Self {
        RunEnd {
            outcome,
            result: None,
            refusal: None,
            code: None,
            kind: None,
            reason: None,
            message: None,
            log_tail: None,
            usage: None,
            session: None,
            model: None,
            outputs: None,
            door_outputs: None,
            last_seq: None,
            changes: None,
            llm: None,
            egress: None,
            mcp: None,
            counts_incomplete: false,
        }
    }

    /// `refused` by `refusal`.
    pub(crate) fn refused(refusal: Refusal) -> Self {
        RunEnd { refusal: Some(refusal), ..RunEnd::of(RunOutcome::Refused) }
    }

    /// `notStarted` for `reason`, saying `message`.
    pub(crate) fn not_started(reason: EndReason, message: impl Into<String>) -> Self {
        RunEnd { reason: Some(reason), message: Some(message.into()), ..RunEnd::of(RunOutcome::NotStarted) }
    }

    /// `failed` for `reason`, saying `message`.
    pub(crate) fn failed(reason: EndReason, message: impl Into<String>) -> Self {
        RunEnd { reason: Some(reason), message: Some(message.into()), ..RunEnd::of(RunOutcome::Failed) }
    }

    /// This end with the container's code, kind and log tail.
    fn with_container(self, end: &ContainerEnd) -> Self {
        RunEnd { code: end.code, kind: end.kind, log_tail: Some(end.logs.clone()), ..self }
    }

    /// This end, or `failed` (`door`) when the run's door ended by itself, with `door`, an end other than `stopped`,
    /// and this end is none of `completed`, `notStarted` and `stopped`: then with the door's code, kind, reason and log
    /// tail, and this end's outputs, usage, session, model, `lastSeq` and changes. `door` is `None` for a run without a
    /// door, or one whose end did not come.
    pub(crate) fn with_door(self, door: Option<&ContainerEnd>) -> Self {
        let Some(door) = door else { return self };
        // A stop is what the caller asked for, whatever its door did, such as a pull that failed.
        let agent_decided =
            matches!(self.outcome, RunOutcome::Completed | RunOutcome::NotStarted | RunOutcome::Stopped);
        if door.outcome == ContainerOutcome::Stopped || agent_decided {
            return self;
        }
        let message = clean(&format!("the run's door ended by itself: {}", door.reason));
        RunEnd {
            outcome: RunOutcome::Failed,
            result: None,
            refusal: None,
            reason: Some(EndReason::Door),
            message: Some(message),
            ..self
        }
        .with_container(door)
    }

    /// This end with the door's `usage` as its `llm`, when the run read one: `budgetExceeded` when the usage says so
    /// and this end is `failed` (`programFailed`) or `invalidOutput`, how the program meets the door's refusal, keeping
    /// every field but `reason`. Every other end keeps its outcome: a `completed` run's result is valid, and the other
    /// reasons of `failed` (`door`, `container`, `noEnd`, …) have another cause than the budget.
    pub(crate) fn with_usage(self, usage: Option<LlmUsage>) -> Self {
        let Some(usage) = usage else { return self };
        let spent = usage.budget_exceeded
            && match self.outcome {
                RunOutcome::Failed => self.reason == Some(EndReason::ProgramFailed),
                RunOutcome::InvalidOutput => true,
                _ => false,
            };
        let end = RunEnd { llm: Some(usage), ..self };
        if spent { RunEnd { outcome: RunOutcome::BudgetExceeded, reason: None, ..end } } else { end }
    }

    /// This end of a run that asked for a `door` or not, with what it read of its door's usage, when it read it: the
    /// usage as by [`with_usage`](Self::with_usage), what its proxy did, its MCP calls, and whether they can be too
    /// low, which they cannot when the agent's program never ran.
    pub(crate) fn with_door_counts(self, door: bool, counts: Option<DoorCounts>) -> Self {
        let ran = self.outcome != RunOutcome::NotStarted;
        let Some(DoorCounts { usage, egress, mcp, complete }) = counts else {
            return RunEnd { counts_incomplete: door && ran, ..self };
        };
        RunEnd { egress, mcp, counts_incomplete: !complete && ran, ..self.with_usage(Some(usage)) }
    }

    /// This end with the fields of a started run: `outputs`, and those of the runner's end when there is one.
    fn started(self, outputs: &str, runner: Option<&RunnerEnd>) -> Self {
        let text = |text: &Option<String>| text.as_deref().map(clean);
        RunEnd {
            outputs: Some(outputs.to_owned()),
            usage: runner.and_then(|end| end.usage.as_ref()).map(Usage::from),
            session: runner.and_then(|end| text(&end.session)),
            model: runner.and_then(|end| text(&end.model)),
            last_seq: runner.and_then(|end| end.last_seq),
            ..self
        }
    }
}

/// The files of `/out` the run reads: `end.json`, and `result.json` with an output schema; and whether the store holds
/// the patch of the changes.
#[derive(Debug, Default)]
pub(crate) struct Files {
    pub(crate) end: Stored,
    pub(crate) result: Stored,
    pub(crate) patch: bool,
}

/// A file of `/out` as the run found it in the output store.
#[derive(Debug, Default)]
pub(crate) enum Stored {
    /// Not in the store.
    #[default]
    Missing,
    /// Larger than the run reads: its size in bytes, from the store's listing; never read.
    TooLarge(u64),
    /// Its contents.
    Read(Vec<u8>),
}

/// Reads the run's files from `store` under the container `outputs`, unless the container never ran, and decides how
/// the run ended; `runtime` is the OCI runtime the container ran under, if the image named one. A store error is tried
/// three times, a second apart.
pub(crate) async fn read_end(
    store: &dyn OutputStore,
    outputs: &str,
    end: &ContainerEnd,
    schema: Option<&Value>,
    runtime: Option<&str>,
) -> RunEnd {
    let files =
        if not_started(end) { Ok(Files::default()) } else { read_files(store, outputs, schema.is_some()).await };
    decide(end, files, schema, outputs, runtime)
}

/// The files, `result.json` only `with_result`, or the last store error after three reads.
async fn read_files(store: &dyn OutputStore, outputs: &str, with_result: bool) -> Result<Files, String> {
    let mut last = String::new();
    for read in 0..READS {
        if read > 0 {
            tokio::time::sleep(READ_PAUSE).await;
        }
        match read_once(store, outputs, with_result).await {
            Ok(files) => return Ok(files),
            Err(error) => last = error.to_string(),
        }
    }
    Err(last)
}

/// One read: the store's listing first, so a file over its cap is never read, as the agent can make `/out` as large as
/// its `outputBytes`.
async fn read_once(store: &dyn OutputStore, outputs: &str, with_result: bool) -> Result<Files, OutputError> {
    let listed = store.files(outputs).await?;
    let end = read_capped(store, outputs, &listed, END_FILE, MAX_END_BYTES).await?;
    let result = match with_result {
        true => read_capped(store, outputs, &listed, RESULT_FILE, MAX_RESULT_BYTES).await?,
        false => Stored::Missing,
    };
    let patch = listed.iter().any(|file| file.path == PATCH_FILE);
    Ok(Files { end, result, patch })
}

/// The file `path` of the listing `listed`, read only when it has at most `cap` bytes.
pub(crate) async fn read_capped(
    store: &dyn OutputStore,
    outputs: &str,
    listed: &[StoredFile],
    path: &str,
    cap: usize,
) -> Result<Stored, OutputError> {
    let Some(size) = listed.iter().find(|file| file.path == path).map(|file| file.size) else {
        return Ok(Stored::Missing);
    };
    if size > cap as u64 {
        return Ok(Stored::TooLarge(size));
    }
    Ok(match store.read_file(outputs, path).await? {
        None => Stored::Missing,
        Some(file) if file.contents.len() > cap => Stored::TooLarge(file.contents.len() as u64),
        Some(file) => Stored::Read(file.contents),
    })
}

/// Whether the container ended without running.
fn not_started(end: &ContainerEnd) -> bool {
    end.outcome == ContainerOutcome::Failed && end.kind == Some(FailureKind::NotStarted)
}

/// How a run ended, from its container's `end`, the `files` read from `/out` (or why they could not be), the spec's
/// output `schema`, the output store's key `outputs` and the container's OCI `runtime`; the first that applies:
///
/// 1. the container `failed` as `notStarted`: `notStarted` (`container`), with `outputs`, as the key holds the run's
///    record and may hold log lines of the container;
/// 2. another `failed`: `failed` (`container`) with its kind; `timedOut`: `timedOut`; `stopped`: `stopped`;
/// 3. for an exited container: the files not read: `failed` (`outputs`); `end.json` missing, over 64 KiB or not a
///    runner's end: `failed` (`noEndFile`), whose message, when `end.json` is missing and the image named a runtime,
///    says that the runtime may keep the container's writes from the outputs ([`missing_end`]); its outcome's exit
///    code not the container's: `failed` (`endMismatch`);
/// 4. the runner's `stopped`: `stopped`; `badInput`, `programFailed` or `runnerFailed`: `failed` with it as the reason;
///    `invalidOutput`: `invalidOutput`;
/// 5. the runner's `completed`: with a schema, `result.json` checked again, as the agent can write it: at most 64 KiB
///    of JSON, no NUL in a string or key, at most 32 levels deep, and valid against the schema, else `invalidOutput`.
///
/// Only an end of 4 or 5 is trusted: `completed`, `invalidOutput` and `failed` (`programFailed`) take the runner's
/// `changes`, with a patch it wrote reported `lost` when the store does not hold it.
pub(crate) fn decide(
    end: &ContainerEnd,
    files: Result<Files, String>,
    schema: Option<&Value>,
    outputs: &str,
    runtime: Option<&str>,
) -> RunEnd {
    if not_started(end) {
        // The container actor exists: its removal's output retention finds the key, which holds the record.
        let not_started = RunEnd::not_started(EndReason::Container, clean(&end.reason));
        return RunEnd { outputs: Some(outputs.to_owned()), ..not_started }.with_container(end);
    }
    let (files, unread) = match files {
        Ok(files) => (files, None),
        Err(error) => (Files::default(), Some(error)),
    };
    let runner: Result<RunnerEnd, String> = match &files.end {
        Stored::Missing => Err(missing_end(runtime)),
        Stored::TooLarge(size) => Err(format!("{END_FILE} is {size} bytes, over {MAX_END_BYTES}")),
        Stored::Read(bytes) => serde_json::from_slice(bytes)
            .map_err(|e| clean(&format!("{END_FILE} is not a runner's end: {}", one_line(&e.to_string())))),
    };
    let started = RunEnd::of(RunOutcome::Failed).started(outputs, runner.as_ref().ok());
    match end.outcome {
        ContainerOutcome::Failed => {
            let failed = RunEnd { reason: Some(EndReason::Container), message: Some(clean(&end.reason)), ..started };
            return failed.with_container(end);
        }
        ContainerOutcome::TimedOut => return RunEnd { outcome: RunOutcome::TimedOut, ..started },
        ContainerOutcome::Stopped => return RunEnd { outcome: RunOutcome::Stopped, ..started },
        ContainerOutcome::Exited => {}
    }
    let failed = |reason: EndReason, message: String| {
        RunEnd { reason: Some(reason), message: Some(clean(&message)), ..started.clone() }.with_container(end)
    };
    if let Some(error) = unread {
        return failed(EndReason::Outputs, format!("the outputs could not be read: {error}"));
    }
    let runner = match runner {
        Ok(runner) => runner,
        Err(why) => return failed(EndReason::NoEndFile, why),
    };
    let expected = runner.outcome.exit_code();
    if end.code != Some(i64::from(expected)) {
        let code = end.code.map_or_else(|| "none".to_owned(), |code| code.to_string());
        let why =
            format!("{END_FILE} says {} (exit code {expected}), but the exit code is {code}", name(runner.outcome));
        return failed(EndReason::EndMismatch, why);
    }
    let message = || runner.message.as_deref().map(clean).unwrap_or_else(|| name(runner.outcome));
    let changes = runner.changes.as_ref().map(|changes| changes_of(changes, files.patch));
    match runner.outcome {
        RunnerOutcome::Completed => match check_result(&files.result, schema) {
            Ok(result) => RunEnd { outcome: RunOutcome::Completed, result, changes, ..started },
            Err(why) => RunEnd { outcome: RunOutcome::InvalidOutput, message: Some(clean(&why)), changes, ..started },
        },
        RunnerOutcome::InvalidOutput => {
            RunEnd { outcome: RunOutcome::InvalidOutput, message: Some(message()), changes, ..started }
        }
        RunnerOutcome::Stopped => RunEnd { outcome: RunOutcome::Stopped, ..started },
        RunnerOutcome::BadInput => failed(EndReason::BadInput, message()),
        RunnerOutcome::ProgramFailed => RunEnd { changes, ..failed(EndReason::ProgramFailed, message()) },
        _ => failed(EndReason::RunnerFailed, message()),
    }
}

/// The run's changes from the runner's record: a patch it wrote is `lost` unless the store holds it (`stored`).
fn changes_of(changes: &ChangesEnd, stored: bool) -> RunChanges {
    let patch = match changes.patch {
        RunnerPatch::Written if stored => PatchState::Written,
        RunnerPatch::Written => PatchState::Lost,
        RunnerPatch::TooLarge => PatchState::TooLarge,
        _ => PatchState::None,
    };
    RunChanges { base: clean(&changes.base), patch, error: changes.error.as_deref().map(clean) }
}

/// Why `end.json` is missing: with a `runtime`, the hint that it may keep the container's writes inside its sandbox,
/// where the copy of `/out` does not see them, as gVisor does without `--overlay2=none`.
fn missing_end(runtime: Option<&str>) -> String {
    let missing = format!("{END_FILE} is missing from the outputs");
    match runtime {
        None => missing,
        Some(runtime) => {
            let flag = if runtime == "runsc" { "; the daemon's runsc needs --overlay2=none" } else { "" };
            format!(
                "{missing}: the container ran under the runtime {runtime:?}, which may keep the container's writes \
                 from the outputs{flag}"
            )
        }
    }
}

/// The runner's name of `outcome`, as in `end.json`.
fn name(outcome: RunnerOutcome) -> String {
    serde_json::to_value(outcome).ok().and_then(|value| value.as_str().map(str::to_owned)).unwrap_or_default()
}

/// The result of `/out/result.json`: `None` without a schema, as the runner does not read it then; else the JSON,
/// checked, or why it is invalid.
fn check_result(stored: &Stored, schema: Option<&Value>) -> Result<Option<Value>, String> {
    let Some(schema) = schema else {
        return Ok(None);
    };
    let bytes = match stored {
        Stored::Missing => return Err(format!("{RESULT_FILE} is missing from the outputs")),
        Stored::TooLarge(size) => return Err(format!("{RESULT_FILE} is {size} bytes, over {MAX_RESULT_BYTES}")),
        Stored::Read(bytes) if bytes.len() > MAX_RESULT_BYTES => {
            return Err(format!("{RESULT_FILE} is {} bytes, over {MAX_RESULT_BYTES}", bytes.len()));
        }
        Stored::Read(bytes) => bytes,
    };
    let result: Value = serde_json::from_slice(bytes)
        .map_err(|e| format!("{RESULT_FILE} is not JSON: {}", one_line(&e.to_string())))?;
    match depth_without_nul(&result) {
        None => return Err(format!("a string or key of {RESULT_FILE} holds a NUL character")),
        Some(depth) if depth > MAX_SPEC_DEPTH => {
            return Err(format!(
                "{RESULT_FILE} has {depth} arrays and objects inside each other, over {MAX_SPEC_DEPTH}"
            ));
        }
        Some(_) => {}
    }
    let validator = compile(schema).map_err(|why| format!("the output schema does not compile: {why}"))?;
    if let Some(error) = validator.iter_errors(&result).next() {
        return Err(format!("{RESULT_FILE} does not match the output schema: {}", one_line(&error.to_string())));
    }
    Ok(Some(result))
}

/// `text` without NUL characters, cut at 1 KiB on a character, so that nothing the agent writes can stop a commit.
pub(crate) fn clean(text: &str) -> String {
    let mut clean: String = text.chars().filter(|c| *c != '\0').collect();
    if clean.len() > MAX_TEXT_BYTES {
        let mut at = MAX_TEXT_BYTES;
        while !clean.is_char_boundary(at) {
            at -= 1;
        }
        clean.truncate(at);
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;
    use cicada_containers::OutputsReport;
    use serde_json::json;

    const OUTPUTS: &str = "agent-run-1";

    fn container(outcome: ContainerOutcome, code: Option<i64>, kind: Option<FailureKind>) -> ContainerEnd {
        ContainerEnd {
            outcome,
            code,
            kind,
            reason: "why".into(),
            logs: "the tail\n".into(),
            outputs: Some(OutputsReport::default()),
        }
    }

    fn exited(code: i64) -> ContainerEnd {
        container(ContainerOutcome::Exited, Some(code), None)
    }

    fn files(end: Option<Value>, result: Option<&[u8]>) -> Result<Files, String> {
        let stored = |bytes: Option<Vec<u8>>| bytes.map_or(Stored::Missing, Stored::Read);
        Ok(Files {
            end: stored(end.map(|end| end.to_string().into_bytes())),
            result: stored(result.map(<[u8]>::to_vec)),
            patch: false,
        })
    }

    fn runner(outcome: &str, code: i64) -> Value {
        json!({"outcome": outcome, "exitCode": code, "session": "s-1", "model": "m", "lastSeq": 7,
            "usage": {"inputTokens": 1, "outputTokens": 2, "cacheReadTokens": 3, "cacheWriteTokens": 4}})
    }

    fn schema() -> Value {
        json!({"type": "object", "required": ["summary"], "properties": {"summary": {"type": "string"}}})
    }

    fn reason(end: &RunEnd) -> (RunOutcome, Option<EndReason>) {
        (end.outcome, end.reason)
    }

    #[test]
    fn a_completed_run_has_its_checked_result_and_the_runners_fields() {
        let end = decide(
            &exited(0),
            files(Some(runner("completed", 0)), Some(br#"{"summary": "ok"}"#)),
            Some(&schema()),
            OUTPUTS,
            None,
        );
        assert_eq!(end.outcome, RunOutcome::Completed);
        assert_eq!(end.result, Some(json!({"summary": "ok"})));
        assert_eq!((end.session.as_deref(), end.model.as_deref(), end.last_seq), (Some("s-1"), Some("m"), Some(7)));
        assert_eq!(end.outputs.as_deref(), Some(OUTPUTS));
        assert_eq!(end.usage.unwrap().cache_write_tokens, 4);
        assert_eq!((end.reason, end.log_tail, end.code), (None, None, None));

        let without = decide(&exited(0), files(Some(runner("completed", 0)), None), None, OUTPUTS, None);
        assert_eq!((without.outcome, without.result), (RunOutcome::Completed, None), "no schema: no result read");
    }

    /// Scenario: A result the agent changed.
    #[test]
    fn a_result_the_agent_changed_is_invalid_output() {
        let completed = || Some(runner("completed", 0));
        let big = format!(r#"{{"summary": "{}"}}"#, "a".repeat(MAX_RESULT_BYTES));
        let deep = format!("{}{}", "[".repeat(40), "]".repeat(40));
        let cases: [(&[u8], &str); 5] = [
            (br#"{"summary": 7}"#, "does not match the output schema"),
            (br#"{"summary": "a\u0000b"}"#, "NUL"),
            (big.as_bytes(), "over 65536"),
            (deep.as_bytes(), "inside each other"),
            (b"{", "not JSON"),
        ];
        for (result, why) in cases {
            let end = decide(&exited(0), files(completed(), Some(result)), Some(&schema()), OUTPUTS, None);
            assert_eq!(end.outcome, RunOutcome::InvalidOutput, "{why}");
            assert!(end.message.as_deref().unwrap().contains(why), "{:?} has {why}", end.message);
            assert_eq!(end.result, None);
            serde_json::to_vec(&end).unwrap();
        }
        let missing = decide(&exited(0), files(completed(), None), Some(&schema()), OUTPUTS, None);
        assert_eq!(missing.outcome, RunOutcome::InvalidOutput);
        let runner = decide(&exited(4), files(Some(runner("invalidOutput", 4)), None), Some(&schema()), OUTPUTS, None);
        assert_eq!(runner.outcome, RunOutcome::InvalidOutput, "the runner's own check");
    }

    /// Scenario: Ends of the container.
    #[test]
    fn the_containers_end_decides_first() {
        let not_started = container(ContainerOutcome::Failed, None, Some(FailureKind::NotStarted));
        let end = decide(&not_started, Ok(Files::default()), None, OUTPUTS, None);
        assert_eq!(reason(&end), (RunOutcome::NotStarted, Some(EndReason::Container)));
        let named = (end.kind, end.message.as_deref(), end.outputs.as_deref());
        assert_eq!(named, (Some(FailureKind::NotStarted), Some("why"), Some(OUTPUTS)), "the key holds the record");

        let oom = container(ContainerOutcome::Failed, Some(137), Some(FailureKind::OutOfMemory));
        let end = decide(&oom, files(Some(runner("completed", 0)), None), None, OUTPUTS, None);
        assert_eq!(reason(&end), (RunOutcome::Failed, Some(EndReason::Container)));
        assert_eq!(
            (end.kind, end.code, end.log_tail.as_deref()),
            (Some(FailureKind::OutOfMemory), Some(137), Some("the tail\n"))
        );

        let timed_out = container(ContainerOutcome::TimedOut, Some(5), None);
        let end = decide(&timed_out, files(Some(runner("stopped", 5)), None), None, OUTPUTS, None);
        assert_eq!(reason(&end), (RunOutcome::TimedOut, None));
        assert_eq!(end.last_seq, Some(7), "the usage of a run that started");

        let stopped = container(ContainerOutcome::Stopped, Some(143), None);
        assert_eq!(decide(&stopped, Ok(Files::default()), None, OUTPUTS, None).outcome, RunOutcome::Stopped);
        let runner_stopped = decide(&exited(5), files(Some(runner("stopped", 5)), None), None, OUTPUTS, None);
        assert_eq!(runner_stopped.outcome, RunOutcome::Stopped);

        let program = json!({"outcome": "programFailed", "exitCode": 1, "message": "the program exited with code 1"});
        let end = decide(&exited(3), files(Some(program), None), None, OUTPUTS, None);
        assert_eq!(reason(&end), (RunOutcome::Failed, Some(EndReason::ProgramFailed)));
        assert_eq!((end.code, end.message.as_deref()), (Some(3), Some("the program exited with code 1")));
        for (outcome, code, why) in [("badInput", 2, EndReason::BadInput), ("runnerFailed", 6, EndReason::RunnerFailed)]
        {
            let end = decide(&exited(code), files(Some(runner(outcome, code)), None), None, OUTPUTS, None);
            assert_eq!(reason(&end), (RunOutcome::Failed, Some(why)));
        }
    }

    /// Scenario: No end file.
    #[test]
    fn no_end_file_is_failed_with_the_code_and_the_log_tail() {
        let end = decide(&exited(6), Ok(Files::default()), None, OUTPUTS, None);
        assert_eq!(reason(&end), (RunOutcome::Failed, Some(EndReason::NoEndFile)));
        assert_eq!((end.code, end.log_tail.as_deref()), (Some(6), Some("the tail\n")));
        let garbage = Files { end: Stored::Read(b"not json".to_vec()), result: Stored::Missing, patch: false };
        assert_eq!(decide(&exited(0), Ok(garbage), None, OUTPUTS, None).reason, Some(EndReason::NoEndFile));
        assert_eq!(end.message.as_deref(), Some("/out/end.json is missing from the outputs"), "no runtime, no hint");
    }

    /// Scenario: An image under runsc, whose daemon keeps the container's writes.
    #[test]
    fn no_end_file_under_a_runtime_says_it_may_keep_the_writes() {
        let end = decide(&exited(0), Ok(Files::default()), None, OUTPUTS, Some("runsc"));
        assert_eq!(reason(&end), (RunOutcome::Failed, Some(EndReason::NoEndFile)));
        let message = end.message.unwrap();
        assert!(message.contains(r#"the runtime "runsc", which may keep the container's writes"#), "{message}");
        assert!(message.ends_with("; the daemon's runsc needs --overlay2=none"), "{message}");
        let other = decide(&exited(0), Ok(Files::default()), None, OUTPUTS, Some("kata")).message.unwrap();
        assert!(other.contains(r#"runtime "kata""#) && !other.contains("overlay2"), "{other}");
        let garbage = Files { end: Stored::Read(b"not json".to_vec()), result: Stored::Missing, patch: false };
        let message = decide(&exited(0), Ok(garbage), None, OUTPUTS, Some("runsc")).message.unwrap();
        assert!(!message.contains("runtime"), "only a missing end.json: {message}");
    }

    /// Scenario: An end file the agent wrote.
    #[test]
    fn an_end_file_whose_code_is_not_the_containers_is_a_mismatch() {
        let end = decide(&exited(6), files(Some(runner("completed", 0)), Some(b"{}")), None, OUTPUTS, None);
        assert_eq!(reason(&end), (RunOutcome::Failed, Some(EndReason::EndMismatch)));
        assert!(end.message.unwrap().contains("exit code is 6"));
    }

    #[test]
    fn a_store_error_is_failed_outputs_for_an_exited_container() {
        let end = decide(&exited(0), Err("down".into()), None, OUTPUTS, None);
        assert_eq!(reason(&end), (RunOutcome::Failed, Some(EndReason::Outputs)));
        assert_eq!(end.outputs.as_deref(), Some(OUTPUTS), "the files stay for the caller");
    }

    #[test]
    fn texts_from_the_end_file_lose_nul_and_are_cut() {
        let long = format!("a\0{}", "é".repeat(1000));
        let program = json!({"outcome": "programFailed", "exitCode": 1, "message": long, "session": "s\0"});
        let end = decide(&exited(3), files(Some(program), None), None, OUTPUTS, None);
        let message = end.message.unwrap();
        assert!(
            !message.contains('\0') && message.len() <= MAX_TEXT_BYTES && message.len() > 1000,
            "{}",
            message.len()
        );
        assert_eq!(end.session.as_deref(), Some("s"));
    }

    /// `end.json` of `outcome` with the step's record `changes`, and whether the store holds the patch.
    fn with_changes(outcome: &str, code: i64, changes: Value, patch: bool) -> Result<Files, String> {
        let mut end = runner(outcome, code);
        end["changes"] = changes;
        files(Some(end), Some(br#"{"summary": "ok"}"#)).map(|files| Files { patch, ..files })
    }

    fn written() -> Value {
        json!({"base": "4f2a9c1e", "patch": "written"})
    }

    /// Scenario: The changes in the answer.
    #[test]
    fn a_trusted_end_gives_its_changes() {
        let completed =
            decide(&exited(0), with_changes("completed", 0, written(), true), Some(&schema()), OUTPUTS, None);
        assert_eq!(completed.outcome, RunOutcome::Completed);
        assert_eq!(
            completed.changes,
            Some(RunChanges { base: "4f2a9c1e".into(), patch: PatchState::Written, error: None })
        );
        let json = serde_json::to_value(&completed).unwrap();
        assert_eq!(json["changes"], json!({"base": "4f2a9c1e", "patch": "written"}));

        let lost = decide(&exited(0), with_changes("completed", 0, written(), false), None, OUTPUTS, None);
        assert_eq!(lost.changes.unwrap().patch, PatchState::Lost, "the store does not hold the patch");

        let invalid =
            decide(&exited(0), with_changes("completed", 0, written(), true), Some(&json!(false)), OUTPUTS, None);
        assert_eq!((invalid.outcome, invalid.changes.is_some()), (RunOutcome::InvalidOutput, true));
        let runner_invalid = decide(&exited(4), with_changes("invalidOutput", 4, written(), true), None, OUTPUTS, None);
        assert_eq!((runner_invalid.outcome, runner_invalid.changes.is_some()), (RunOutcome::InvalidOutput, true));

        let error = json!({"base": "4f2a9c1e", "patch": "none", "error": format!("git add: \0{}", "é".repeat(1000))});
        let failed = decide(&exited(3), with_changes("programFailed", 3, error, false), None, OUTPUTS, None);
        assert_eq!(reason(&failed), (RunOutcome::Failed, Some(EndReason::ProgramFailed)));
        let changes = failed.changes.unwrap();
        assert_eq!(changes.patch, PatchState::None);
        let error = changes.error.unwrap();
        assert!(error.starts_with("git add: é") && error.len() <= MAX_TEXT_BYTES, "{error}");

        let too_large = json!({"base": "4f2a9c1e", "patch": "tooLarge"});
        let end = decide(&exited(0), with_changes("completed", 0, too_large, false), None, OUTPUTS, None);
        assert_eq!(end.changes.unwrap().patch, PatchState::TooLarge);
    }

    /// Scenario: A forged record. The agent can write `end.json` when the runner does not: on a stop, a timeout or a
    /// failure of the container, and when its outcome is not the container's exit.
    #[test]
    fn an_end_that_is_not_trusted_gives_no_changes() {
        let forged = || with_changes("completed", 0, written(), true);
        let untrusted = [
            container(ContainerOutcome::Stopped, Some(143), None),
            container(ContainerOutcome::TimedOut, Some(5), None),
            container(ContainerOutcome::Failed, Some(137), Some(FailureKind::OutOfMemory)),
            exited(6),
        ];
        for end in untrusted {
            let run = decide(&end, forged(), None, OUTPUTS, None);
            assert_eq!(run.changes, None, "{:?}", run.outcome);
        }
        for (outcome, code) in [("stopped", 5), ("badInput", 2), ("runnerFailed", 6)] {
            let run = decide(&exited(code), with_changes(outcome, code, written(), true), None, OUTPUTS, None);
            assert_eq!(run.changes, None, "{outcome}");
        }
    }

    /// Scenario: A door that ends by itself, decided: only a door's end other than `stopped` changes the run's end, and
    /// only one that is none of `completed`, `notStarted` and `stopped`.
    #[test]
    fn a_door_that_ended_by_itself_fails_a_run_that_did_not_complete() {
        let program_failed = decide(&exited(3), files(Some(runner("programFailed", 3)), None), None, OUTPUTS, None);
        let mut door = exited(2);
        door.reason = "exited with code 2".into();
        door.logs = "cicada-sandbox door: bad door.json\n".into();
        let failed = program_failed.clone().with_door(Some(&door));
        assert_eq!(reason(&failed), (RunOutcome::Failed, Some(EndReason::Door)));
        assert_eq!((failed.code, failed.kind), (Some(2), None), "the door's");
        assert_eq!(failed.message.as_deref(), Some("the run's door ended by itself: exited with code 2"));
        assert_eq!(failed.log_tail.as_deref(), Some("cicada-sandbox door: bad door.json\n"));
        let kept = (failed.session.as_deref(), failed.last_seq, failed.outputs.as_deref(), failed.model.as_deref());
        assert_eq!(kept, (Some("s-1"), Some(7), Some(OUTPUTS), Some("m")), "the agent's");
        assert_eq!(failed.usage.unwrap().output_tokens, 2);

        let timed_out = container(ContainerOutcome::TimedOut, None, None);
        let failed_door = container(ContainerOutcome::Failed, None, Some(FailureKind::RuntimeErrors));
        for door in [&timed_out, &failed_door] {
            let failed = program_failed.clone().with_door(Some(door));
            assert_eq!(reason(&failed), (RunOutcome::Failed, Some(EndReason::Door)));
        }
        let stopped = container(ContainerOutcome::Stopped, Some(143), None);
        assert_eq!(program_failed.clone().with_door(Some(&stopped)), program_failed, "stopped by the run");
        assert_eq!(program_failed.clone().with_door(None), program_failed, "no door, or no end of it");

        let completed = decide(&exited(0), files(Some(runner("completed", 0)), None), None, OUTPUTS, None);
        assert_eq!(completed.clone().with_door(Some(&door)), completed);
        let not_started = container(ContainerOutcome::Failed, None, Some(FailureKind::NotStarted));
        let not_started = decide(&not_started, files(None, None), None, OUTPUTS, None);
        assert_eq!(not_started.clone().with_door(Some(&door)), not_started, "a caller may retry it");
        let run_stopped = decide(&stopped, files(None, None), None, OUTPUTS, None);
        assert_eq!(run_stopped.outcome, RunOutcome::Stopped);
        assert_eq!(run_stopped.clone().with_door(Some(&door)), run_stopped, "what its caller asked for");
        let agent_timed_out = decide(&timed_out, files(None, None), None, OUTPUTS, None);
        assert_eq!(reason(&agent_timed_out.with_door(Some(&door))), (RunOutcome::Failed, Some(EndReason::Door)));
    }

    /// The door's usage, past its budget or not.
    fn spent(budget_exceeded: bool) -> LlmUsage {
        LlmUsage { cost_nano_usd: 7, budget_exceeded, ..LlmUsage::default() }
    }

    /// Scenario: A spent budget, decided: only `failed` (`programFailed`) and `invalidOutput` answer `budgetExceeded`,
    /// with every field of the end but its reason.
    #[test]
    fn a_spent_budget_replaces_program_failed_and_invalid_output() {
        let program_failed = decide(&exited(3), with_changes("programFailed", 3, written(), true), None, OUTPUTS, None);
        let spent_end = program_failed.clone().with_usage(Some(spent(true)));
        assert_eq!(reason(&spent_end), (RunOutcome::BudgetExceeded, None));
        let expected = RunEnd {
            outcome: RunOutcome::BudgetExceeded,
            reason: None,
            llm: Some(spent(true)),
            ..program_failed.clone()
        };
        assert_eq!(spent_end, expected, "every other field kept");
        assert!(spent_end.changes.is_some() && spent_end.log_tail.is_some() && spent_end.code == Some(3));
        assert_eq!(serde_json::to_value(&spent_end).unwrap()["outcome"], "budgetExceeded");

        let invalid = decide(&exited(4), files(Some(runner("invalidOutput", 4)), None), None, OUTPUTS, None);
        let spent_end = invalid.clone().with_usage(Some(spent(true)));
        assert_eq!(spent_end, RunEnd { outcome: RunOutcome::BudgetExceeded, llm: Some(spent(true)), ..invalid });

        let within = program_failed.clone().with_usage(Some(spent(false)));
        assert_eq!(within, RunEnd { llm: Some(spent(false)), ..program_failed.clone() }, "within its budget");
        assert_eq!(program_failed.clone().with_usage(None), program_failed, "no usage read");
    }

    /// Scenarios: A completed run past its budget, and Another failure past the budget: every other end keeps its
    /// outcome and reason, with the usage that says `budgetExceeded`.
    #[test]
    fn a_spent_budget_keeps_every_other_end() {
        let oom = container(ContainerOutcome::Failed, Some(137), Some(FailureKind::OutOfMemory));
        let mut door = exited(2);
        door.reason = "exited with code 2".into();
        let program_failed = || decide(&exited(3), files(Some(runner("programFailed", 3)), None), None, OUTPUTS, None);
        let ends = [
            decide(&exited(0), files(Some(runner("completed", 0)), Some(b"{}")), None, OUTPUTS, None),
            decide(&oom, files(Some(runner("programFailed", 3)), None), None, OUTPUTS, None),
            decide(&exited(6), files(Some(runner("completed", 0)), None), None, OUTPUTS, None),
            decide(&exited(0), Err("down".into()), None, OUTPUTS, None),
            decide(&exited(6), files(Some(runner("runnerFailed", 6)), None), None, OUTPUTS, None),
            decide(&exited(6), Ok(Files::default()), None, OUTPUTS, None),
            decide(&container(ContainerOutcome::TimedOut, Some(5), None), Ok(Files::default()), None, OUTPUTS, None),
            program_failed().with_door(Some(&door)),
            RunEnd::failed(EndReason::NoEnd, "no end"),
        ];
        for end in ends {
            let spent_end = end.clone().with_usage(Some(spent(true)));
            assert_eq!(spent_end, RunEnd { llm: Some(spent(true)), ..end.clone() }, "{:?}", reason(&end));
        }
    }
}
