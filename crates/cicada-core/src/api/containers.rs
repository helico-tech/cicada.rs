//! The bodies of the container routes (ADR 0132): `/containers`, the container jobs of every type,
//! `/containers/{type}/{key}`, one of them, its log at `/log` and `/log/stream` (ADR 0138), and its stored files at
//! `/files` (ADR 0141); the contents of a file, at `/files/content`, are no JSON. `cicada-containers` serves them
//! behind its feature `http`; they are here because `cicada-client` and `cicada-app` speak them and do not depend on
//! that crate.
//!
//! No body has the request of a job, as it can hold tokens in its environment; `GET /actors/{type}/{key}` has it. The
//! [`reason`](ContainerEndView::reason) of an end can quote a part of it. Only [`ContainerEndView::outputs`] can be
//! absent; every other absent value is `null`.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::address::ActorAddress;
use crate::store::NodeId;
use crate::time::{Timestamp, serde_instant};

/// Where a container job is, from its actor's phase and end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ContainerStatus")]
#[non_exhaustive]
pub enum ContainerJobStatus {
    /// Nothing asked yet: no start, stop or remove.
    New,
    /// Asked to run and not started: an image that is pulled, inputs that are copied, or tries after a runtime error.
    /// Also a job that is stopped before its start, until its end is recorded.
    Starting,
    /// Its container was started and has not been seen to end.
    Running,
    /// Its container ended; its log and its files go into the output store.
    Collecting,
    /// It exited by itself with code 0.
    Succeeded,
    /// It exited with another code, or the runtime failed it, or it could not run; its end says which.
    Failed,
    /// It ran past its deadline and was stopped.
    TimedOut,
    /// It was stopped on request, or never made.
    Stopped,
}

impl ContainerJobStatus {
    /// Every status.
    pub const ALL: [Self; 8] = [
        Self::New,
        Self::Starting,
        Self::Running,
        Self::Collecting,
        Self::Succeeded,
        Self::Failed,
        Self::TimedOut,
        Self::Stopped,
    ];

    /// The status that the wire names `name`, such as `timedOut`.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.name() == name)
    }

    /// Whether the end of the job is recorded.
    pub fn is_ended(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::TimedOut | Self::Stopped)
    }

    /// The status as the wire names it, such as `timedOut`.
    pub fn name(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Collecting => "collecting",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::TimedOut => "timedOut",
            Self::Stopped => "stopped",
        }
    }
}

/// A container job in the list `GET /containers`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ContainerSummaryView {
    /// The job's canonical address, e.g. `cicada.container/build-42`.
    pub address: ActorAddress,
    /// The container job type, e.g. `cicada.container`.
    #[serde(rename = "type")]
    pub job_type: String,
    /// The job's key, decoded.
    pub key: String,
    /// Where the job is.
    pub status: ContainerJobStatus,
    /// The container's name in the runtime and its key in the output store. Null for a key that names no container and,
    /// when this node does not know the type, for a job before its first step and for one started before 0.42.0.
    pub name: Option<String>,
    /// The exit code, when the runtime gave one.
    pub code: Option<i64>,
    /// Store time of the creation of the job, not of its container.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub created_at: Timestamp,
    /// Store time at which the actor saw its container started; null before that, and for one started before 0.42.0.
    /// Null does not mean that the container never ran: after a crash or errors of the runtime the actor may not have
    /// seen it until its end.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub started_at: Option<Timestamp>,
    /// Store time at which the end was recorded; null before that, and for one that ended before 0.42.0.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub ended_at: Option<Timestamp>,
    /// Whether the container was removed after its end. Its stored log and files may remain.
    pub removed: bool,
    /// The actor whose turn created the job, such as a flow run or an agent run; null for an independent one.
    pub parent: Option<ActorAddress>,
    /// The job's labels, name to value; `{}` for none.
    pub labels: BTreeMap<String, String>,
}

impl ContainerSummaryView {
    /// The view of the job at `address`, created at `created_at`, with `status`, and none of the rest.
    pub fn new(address: ActorAddress, status: ContainerJobStatus, created_at: Timestamp) -> Self {
        Self {
            job_type: address.type_name().to_string(),
            key: address.name(),
            address,
            status,
            name: None,
            code: None,
            created_at,
            started_at: None,
            ended_at: None,
            removed: false,
            parent: None,
            labels: BTreeMap::new(),
        }
    }
}

/// One page of `GET /containers`.
///
/// Paging: pass [`Self::next`] back as the `cursor` query parameter, with the same filters and order. After an upgrade
/// that rebuilt the list a cursor can be `409 projection-version-changed`: read again from the first page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "ContainerSummaryViewPage")]
pub struct ContainerPage {
    /// The jobs, by their creation.
    pub items: Vec<ContainerSummaryView>,
    /// Opaque cursor of the next page, or null when this is the last one.
    pub next: Option<String>,
    /// False while the list is still being built for the first time, or again after an upgrade, so jobs can be missing.
    pub complete: bool,
}

/// A container job, as `GET /containers/{type}/{key}` has it. Its request is left out, as it can hold tokens in its
/// environment: `GET /actors/{type}/{key}` has it. The end can quote a part of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ContainerView {
    /// What the list has of it; on the wire these fields are beside the others.
    #[serde(flatten)]
    pub summary: ContainerSummaryView,
    /// What is wanted; null before the first message.
    pub goal: Option<ContainerGoal>,
    /// The only node or worker that runs the turns of the job, and so has its container; null when any may.
    #[schemars(length(max = 200))]
    pub pinned_to: Option<NodeId>,
    /// When a running container is stopped with the outcome `timedOut`; null without a timeout.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub deadline: Option<Timestamp>,
    /// Runtime errors in a row: above 0, the job is trying again.
    pub errors: u32,
    /// The end, once recorded.
    pub end: Option<ContainerEndView>,
    /// Why the end could not be sent to the actor that waits for it; null when it was sent, or not yet.
    pub undelivered: Option<String>,
    /// What this node can read of the log.
    pub log: ContainerLogInfo,
}

impl ContainerView {
    /// The view of the job of `summary` with this `log`, and none of the rest.
    pub fn new(summary: ContainerSummaryView, log: ContainerLogInfo) -> Self {
        Self { summary, goal: None, pinned_to: None, deadline: None, errors: 0, end: None, undelivered: None, log }
    }
}

/// What is wanted of a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ContainerGoal {
    /// Running until it ends.
    Run,
    /// Stopped, with its end recorded.
    Stop,
    /// Removed, after its end is recorded.
    Remove,
}

/// How a container ended, as its actor recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "ContainerEnd")]
pub struct ContainerEndView {
    /// How it ended.
    pub outcome: ContainerOutcome,
    /// The exit code, when the runtime gave one.
    pub code: Option<i64>,
    /// Why it failed, only with the outcome `failed`; null also for one that failed before 0.21.0.
    pub kind: Option<ContainerFailureKind>,
    /// Why, in words of the job or of the runtime, which can quote a part of the request, such as the image, a program
    /// or a path on the host; at most 1 KiB.
    pub reason: String,
    /// The tail of its output, stdout and stderr together: at most 200 lines and 16 KiB by default.
    pub logs: String,
    /// What went into the output store; absent when nothing ran or the job has no store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<ContainerOutputsReport>,
}

/// How a container ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ContainerOutcome {
    /// By itself, with its code.
    Exited,
    /// The runtime ended it, or it could not run.
    Failed,
    /// It ran past its deadline.
    TimedOut,
    /// On request, or it was never made.
    Stopped,
}

/// Why a container failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ContainerFailureKind {
    /// It never ran: its image, its request or its inputs were refused, or its name was taken.
    NotStarted,
    /// The runtime killed it for lack of memory.
    OutOfMemory,
    /// The runtime reported another failure of a started container.
    RuntimeEnded,
    /// A started container was gone.
    Missing,
    /// The runtime failed too often in a row. The container may still run.
    RuntimeErrors,
}

/// What went into the output store when a container ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerOutputsReport {
    /// How many files were stored.
    pub stored: u32,
    /// Their bytes together.
    pub bytes: u64,
    /// How many entries were left out.
    pub skipped: u32,
    /// The first of them, at most 10.
    #[schemars(length(max = 10))]
    pub first_skipped: Vec<ContainerSkippedFile>,
    /// Why the outputs could not be stored; what was stored before the error stays.
    pub error: Option<String>,
    /// Whether the stored log has only the first lines of the log.
    pub log_cut: bool,
}

/// A file left out of the stored outputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerSkippedFile {
    /// Its path in the container, or the archive's name of an entry outside the folder.
    pub path: String,
    /// Why it was left out, such as its size and the bytes left.
    pub reason: String,
}

/// What this node can read of the log of a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerLogInfo {
    /// Where this node reads it from.
    pub source: ContainerLogSource,
    /// The lines in the output store; 0 without a store.
    pub lines: u64,
    /// The bytes of the text of those lines.
    pub bytes: u64,
    /// Whether the stored log is cut at its cap, so that it has only the first lines.
    pub cut: bool,
}

/// Where a node reads the log of a container from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ContainerLogSource {
    /// The container itself, through this node's container runtime: live.
    Container,
    /// The output store alone. While the container runs, it is a few seconds behind.
    Store,
    /// The tail kept in the job's end: neither the container nor a stored log is there.
    Tail,
    /// Nothing here yet: the container was not made, or it runs where this node's runtime does not reach and no
    /// archiver stores its log. Ask a node on that host.
    None,
}

/// One page of `GET /containers/{type}/{key}/log`, oldest line first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerLogPage {
    /// The lines.
    pub items: Vec<ContainerLogLine>,
    /// The `cursor` of the next page; null when this node has no more lines now.
    pub next: Option<String>,
    /// Where the log goes on after this page. While `ended` is false, read again from here for newer lines, or open the
    /// stream from here. Null in the source `tail`, and while a read with `tail` has no log yet to be the last lines
    /// of.
    pub position: Option<String>,
    /// Where the lines come from.
    pub source: ContainerLogSource,
    /// Whether lines can be missing after the last one: the stored log is cut at its cap, nothing says that it is
    /// whole, or this node has nothing of what came after the `cursor`, and the container is not here.
    pub cut: bool,
    /// Whether the job ended and its log is complete here: with a null `next`, no line will follow.
    pub ended: bool,
}

/// A line of the log of a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerLogLine {
    /// The text, without its line end. A line over 16 KiB comes in parts, each an item.
    pub text: String,
    /// The stream it was written to; null in the source `tail`, which mixes both.
    pub stream: Option<ContainerLogStream>,
    /// When the runtime took the line; null in the source `tail`.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub time: Option<Timestamp>,
    /// Where to go on after this line: the `cursor` of a later read, also on another node. Null in the source `tail`.
    pub position: Option<String>,
}

/// The stream that a line was written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ContainerLogStream {
    /// Standard output.
    Out,
    /// Standard error.
    Err,
}

/// The data of the event `source` of `GET /containers/{type}/{key}/log/stream`: the first event, and again when it
/// changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerLogOrigin {
    /// Where this node reads the log from.
    pub source: ContainerLogSource,
    /// The only node or worker that runs the turns of the job, and so has its container; null when any may.
    #[schemars(length(max = 200))]
    pub pinned_to: Option<NodeId>,
    /// Where the log goes on when no line follows at once, also the `id` of the event: a reader that is cut off before
    /// its first line connects again from here, and misses none that came meanwhile.
    pub position: Option<String>,
}

/// The data of the event `end` of `GET /containers/{type}/{key}/log/stream`: the job has ended, and this node sent
/// every line that it can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerLogEnd {
    /// How the job ended; null when its actor is gone.
    pub status: Option<ContainerJobStatus>,
    /// Whether lines can be missing after the last one, as in [`ContainerLogPage::cut`].
    pub cut: bool,
}

/// The data of the event `failed` of `GET /containers/{type}/{key}/log/stream`: this node could not read on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerLogFailure {
    /// What failed, for a person; the node's own log has more.
    pub message: String,
}

/// Response of `GET /containers/{type}/{key}/files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerFileListView {
    /// The files, by path. At most as many as the job may store, 1000 by default.
    pub items: Vec<ContainerFileView>,
    /// False while the job has not ended: its files are stored at its end, so the list can still grow.
    pub complete: bool,
    /// Whether files of this job are kept. After the end: whether its files went into an output store, or some of them
    /// before that failed. It can be a store that this node does not read; the list is then empty. Before the end:
    /// whether this node has an output store for the job's type. True also for a job that left no file.
    pub stored: bool,
}

/// A stored file of a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerFileView {
    /// Its absolute path in the container, e.g. `/out/report.html`; the `path` of the download.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its permission bits, as a number: 420 is `0644`.
    pub mode: u32,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_status_has_the_name_of_its_wire_form() {
        for status in ContainerJobStatus::ALL {
            assert_eq!(json!(status), json!(status.name()));
            assert_eq!(ContainerJobStatus::from_name(status.name()), Some(status));
        }
        assert_eq!(ContainerJobStatus::from_name("timed-out"), None);
    }

    #[test]
    fn a_view_of_one_job_has_the_fields_of_the_list_beside_its_own() {
        let created = crate::time::parse_instant("2026-12-26T10:00:00Z").unwrap();
        let address = ActorAddress::parse("ci.build/a%2Fb").unwrap();
        let log = ContainerLogInfo { source: ContainerLogSource::None, lines: 0, bytes: 0, cut: false };
        let view = ContainerView::new(ContainerSummaryView::new(address, ContainerJobStatus::New, created), log);
        let wire = json!(view);
        assert_eq!((&wire["type"], &wire["key"], &wire["summary"]), (&json!("ci.build"), &json!("a/b"), &json!(null)));
        assert_eq!(serde_json::from_value::<ContainerView>(wire).unwrap(), view);
    }
}
