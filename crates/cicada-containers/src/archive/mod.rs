//! The [`LogArchiver`]: follows the logs of a job's containers and keeps them in an [`OutputStore`], in a task of its
//! own.

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::task::{Id, JoinSet};
use tokio::time::{Instant, sleep_until};

use crate::store_log::{Copied, CopyError, LogCap, LogCopy};
use crate::{
    ContainerRuntime, ContainerStatus, ContainerSummary, ErrorKind, LOG_PAGE_MAX, Label, OutputErrorKind, OutputStore,
    PREFIX_LABEL,
};

/// Failed reads of a container, or failed lists, in a row before the wait between tries grows.
const FAILURES_BEFORE_BACKOFF: u32 = 5;
/// The longest wait between tries after failures.
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// The settings of a [`LogArchiver`], checked by [`LogArchiver::new`].
///
/// ```
/// use std::time::Duration;
/// use cicada_containers::ArchiveSettings;
///
/// let mut settings = ArchiveSettings::new();
/// assert_eq!((settings.interval, settings.page_lines, settings.max_parallel), (Duration::from_secs(2), 500, 16));
/// settings.interval = Duration::from_secs(5);
/// ```
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveSettings {
    /// The time between rounds, and the base of the wait after failures; 2 s, and more than zero. Each round makes
    /// Docker scan every followed log from its cursor's second, so keep it at a few seconds.
    pub interval: Duration,
    /// The `max_lines` of each [`logs_since`](ContainerRuntime::logs_since) call; 500, and 1 to [`LOG_PAGE_MAX`].
    pub page_lines: u32,
    /// The most log reads at once; 16, and at least 1.
    pub max_parallel: usize,
    /// The most lines of one container's log to store; 100,000. At this or at
    /// [`stored_log_bytes`](Self::stored_log_bytes), whichever comes first, the archiver marks the stored log as
    /// [`cut`](crate::LogEnd::cut) and reads that container no more. Give it the value of the container actor's
    /// [`stored_log_lines`](crate::ContainerSettings::stored_log_lines).
    pub stored_log_lines: u64,
    /// The most bytes of text of one container's log to store; 64 MiB. A line that does not fit whole is not stored.
    pub stored_log_bytes: u64,
}

impl ArchiveSettings {
    /// The defaults.
    pub fn new() -> Self {
        Self {
            interval: Duration::from_secs(2),
            page_lines: 500,
            max_parallel: 16,
            stored_log_lines: LogCap::DEFAULT.lines,
            stored_log_bytes: LogCap::DEFAULT.bytes,
        }
    }

    /// The wait before the next try after `failures` failures in a row: the interval, and from the fifth on the
    /// interval times `2^(failures − 5)`, at most 60 s.
    fn backoff(&self, failures: u32) -> Duration {
        let Some(over) = failures.checked_sub(FAILURES_BEFORE_BACKOFF) else { return self.interval };
        1u32.checked_shl(over)
            .and_then(|factor| self.interval.checked_mul(factor))
            .map_or(MAX_BACKOFF, |wait| wait.min(MAX_BACKOFF))
    }
}

impl Default for ArchiveSettings {
    fn default() -> Self {
        Self::new()
    }
}

/// [`ArchiveSettings`] out of their bounds; it prints why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InvalidArchive(String);

/// Follows the log of every container of a container job and keeps it in an [`OutputStore`], so it survives the
/// container's removal. It runs as a task, not in actor turns: a host runs [`run`](Self::run) as an app task or spawns
/// it itself. The container actor with the same store
/// ([`ContainerActor::with_store`](crate::ContainerActor::with_store)) stores the rest of each log at the end in its
/// own turns, where a long read needs the job's [`MAX_TURN`](crate::ContainerJob::MAX_TURN); the guarded append keeps
/// each line once between the two.
///
/// **Which containers.** The containers [`list`](ContainerRuntime::list) gives for the label [`PREFIX_LABEL`] with the
/// job's prefix, which the container actor puts on every container it creates. Only existing containers are followed:
/// one that is removed between a round's list and its first read leaves at most the empty start of a log. A container
/// that is removed and made again under its name is another one, also between two rounds: the archiver tells them apart
/// by [`ContainerSummary::id`].
///
/// **Rounds that never wait.** Each [`interval`](ArchiveSettings::interval), a round lists the containers and starts a
/// read for each one that is neither drained nor still being read, up to
/// [`max_parallel`](ArchiveSettings::max_parallel) reads at once, without waiting for them: a slow log holds up only
/// itself. A read takes the stored cursor from [`log_end`](OutputStore::log_end) and appends each page of
/// [`logs_since`](ContainerRuntime::logs_since) with the guarded [`append_logs`](OutputStore::append_logs), up to a
/// short page. A running container is read again in later rounds; an ended one is drained once and then skipped, and so
/// is one whose stored log reached the [cap](ArchiveSettings::stored_log_lines), also while it runs. So
/// every line is stored once and in order, also after a restart and with two archivers on one store, as the second
/// writer of a page fails with `Conflict` and reads the cursor again. An append of a container that is gone, still on
/// its way when a [`remove`](OutputStore::remove) made room for a new one of its name, fails with `Conflict` too. One
/// case is left: the new log has reached the very cursor that append follows, the same second and the same count of
/// lines in it. Each archiver repeats every log scan of its daemon: run one per Docker daemon.
///
/// **Errors.** Nothing ends `run` but `stop`. A failed `list` is tried again next round. A container whose log is
/// `Unsupported` is drained, and logged once; one that is gone (`Conflict`) is dropped; every other error, of the
/// runtime or the store, is tried again in a later round, with a wait that doubles from the fifth failure in a row,
/// at most 60 s. A store's `Conflict` reads the cursor again next round, and its `Invalid` skips the container.
///
/// **Limits.** A container made before the label existed is not followed. Lines a container writes after the last
/// read, when it is removed before the next round, are not stored, unless its actor has the store and collects them
/// at the end: by default the actor removes a container right after its end
/// ([`remove_on_end`](crate::ContainerSettings::remove_on_end)), so give it the store.
///
/// ```
/// use std::sync::Arc;
/// use std::time::Duration;
/// use cicada_containers::{
///     ArchiveSettings, ContainerRuntime, ContainerSpec, FakeRuntime, LogArchiver, MemoryOutputStore, OutputStore,
///     PREFIX_LABEL,
/// };
///
/// # #[tokio::main(flavor = "current_thread", start_paused = true)]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let runtime = FakeRuntime::new();
/// let mut spec = ContainerSpec::new("ci-1", "alpine:3");
/// spec.labels.insert(PREFIX_LABEL.into(), "ci-".into()); // as the container actor does
/// runtime.create(&spec).await?;
/// runtime.set_logs("ci-1", "hello\nworld");
///
/// let store = MemoryOutputStore::new();
/// let archiver = LogArchiver::new(Arc::new(runtime), Arc::new(store.clone()), "ci-", ArchiveSettings::new())?;
/// archiver.run(tokio::time::sleep(Duration::from_secs(1))).await;
/// assert_eq!(store.read_logs("ci-1", 0, 10).await?[1].line.text, "world");
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct LogArchiver {
    runtime: Arc<dyn ContainerRuntime>,
    store: Arc<dyn OutputStore>,
    label: Label,
    settings: ArchiveSettings,
}

impl LogArchiver {
    /// An archiver of the containers of `runtime` that carry the label [`PREFIX_LABEL`](crate::PREFIX_LABEL) with the
    /// value `prefix`, the container actor's prefix, into `store`. Fails when
    /// [`page_lines`](ArchiveSettings::page_lines) is not 1 to [`LOG_PAGE_MAX`], when
    /// [`interval`](ArchiveSettings::interval) is zero, and when [`max_parallel`](ArchiveSettings::max_parallel) is 0.
    pub fn new(
        runtime: Arc<dyn ContainerRuntime>,
        store: Arc<dyn OutputStore>,
        prefix: impl Into<String>,
        settings: ArchiveSettings,
    ) -> Result<Self, InvalidArchive> {
        if !(1..=LOG_PAGE_MAX).contains(&settings.page_lines) {
            return Err(InvalidArchive(format!("page_lines is {}, not 1 to {LOG_PAGE_MAX}", settings.page_lines)));
        }
        if settings.interval.is_zero() {
            return Err(InvalidArchive("interval is zero".into()));
        }
        if settings.max_parallel == 0 {
            return Err(InvalidArchive("max_parallel is 0".into()));
        }
        Ok(Self { runtime, store, label: Label::new(PREFIX_LABEL, prefix.into()), settings })
    }

    /// Archives in rounds until `stop` completes, then returns; the reads still going are dropped, which loses
    /// nothing, as each page is stored with its cursor in one write. No error ends it.
    pub async fn run(self, stop: impl Future<Output = ()>) {
        let mut stop = pin!(stop);
        let mut rounds = Rounds::default();
        let mut reads = JoinSet::new();
        let mut next_round = Instant::now();
        loop {
            tokio::select! {
                () = &mut stop => return,
                Some(done) = reads.join_next_with_id() => rounds.finish(&self.settings, done),
                () = sleep_until(next_round) => {
                    tokio::select! {
                        () = &mut stop => return,
                        wait = self.round(&mut rounds, &mut reads) => next_round = Instant::now() + wait,
                    }
                }
            }
        }
    }

    /// Lists the containers and starts the reads that are due; gives the wait before the next round.
    async fn round(&self, rounds: &mut Rounds, reads: &mut JoinSet<Outcome>) -> Duration {
        let listed = match self.runtime.list(&self.label).await {
            Ok(listed) => listed,
            Err(e) => {
                rounds.list_failures += 1;
                tracing::warn!(label = %self.label.value, failures = rounds.list_failures, "container logs: list failed: {e}");
                return self.settings.backoff(rounds.list_failures);
            }
        };
        rounds.list_failures = 0;
        let containers: HashSet<Container> = listed.iter().map(Container::of).collect();
        rounds.done.retain(|container| containers.contains(container));
        rounds.failures.retain(|container, _| containers.contains(container));
        // From after the last container started, so that more containers than `max_parallel` take turns.
        let split = rounds.last.as_ref().map_or(0, |last| listed.partition_point(|c| c.name <= *last));
        let now = Instant::now();
        for summary in listed[split..].iter().chain(&listed[..split]) {
            if reads.len() >= self.settings.max_parallel {
                break;
            }
            let container = Container::of(summary);
            let waiting = rounds.failures.get(&container).is_some_and(|failure| failure.not_before > now);
            if rounds.done.contains(&container) || rounds.reading.values().any(|r| *r == container) || waiting {
                continue;
            }
            let name = &summary.name;
            let ended = matches!(summary.status, ContainerStatus::Exited { .. } | ContainerStatus::Failed { .. });
            let cap = LogCap { lines: self.settings.stored_log_lines, bytes: self.settings.stored_log_bytes };
            let read = read(self.runtime.clone(), self.store.clone(), name.clone(), self.settings.page_lines, cap);
            let id = reads.spawn(async move { read.await.map(|cut| ended || cut) }).id();
            rounds.reading.insert(id, container);
            rounds.last = Some(name.clone());
        }
        self.settings.interval
    }
}

/// What a read gives: `Ok(finished)` once it read to a short page or the cap, with whether nothing is left to store:
/// the container had ended before it, or the stored log is cut.
type Outcome = Result<bool, CopyError>;

/// A container as the archiver knows it between rounds: by its name and by the id the runtime gives, so one that was
/// made again under its name is another.
#[derive(PartialEq, Eq, Hash)]
struct Container {
    name: String,
    id: Option<String>,
}

impl Container {
    fn of(summary: &ContainerSummary) -> Self {
        Self { name: summary.name.clone(), id: summary.id.clone() }
    }
}

/// The archiver's memory between rounds.
#[derive(Default)]
struct Rounds {
    /// The containers being read, by the id of their read.
    reading: HashMap<Id, Container>,
    /// The containers not to read again: drained after their end, cut at the cap, with an `Unsupported` log, or
    /// `Invalid` for the store. Pruned to the listed containers each round.
    done: HashSet<Container>,
    /// Failed reads in a row, by container. Pruned to the listed containers each round.
    failures: HashMap<Container, Failures>,
    /// Failed lists in a row.
    list_failures: u32,
    /// The name of the last container a round started a read for.
    last: Option<String>,
}

/// Failed reads in a row of one container, and when it may be read again.
struct Failures {
    count: u32,
    not_before: Instant,
}

impl Rounds {
    /// Takes in the outcome of a finished read.
    fn finish(&mut self, settings: &ArchiveSettings, done: Result<(Id, Outcome), tokio::task::JoinError>) {
        let (id, outcome) = match done {
            Ok((id, outcome)) => (id, outcome),
            Err(e) => {
                let id = e.id();
                let Some(container) = self.reading.remove(&id) else { return };
                tracing::warn!(container = %container.name, "container logs: the read panicked: {e}");
                self.failed(settings, container);
                return;
            }
        };
        let Some(container) = self.reading.remove(&id) else { return };
        match outcome {
            Ok(finished) => {
                self.failures.remove(&container);
                if finished {
                    self.done.insert(container);
                }
            }
            Err(CopyError::Runtime(e)) => match e.kind {
                ErrorKind::Unsupported => {
                    tracing::warn!(container = %container.name, "container logs: not archived, the log cannot be read: {e}");
                    self.failures.remove(&container);
                    self.done.insert(container);
                }
                // Gone: the next list no longer has it.
                ErrorKind::Conflict => {
                    self.failures.remove(&container);
                }
                _ => {
                    tracing::warn!(container = %container.name, "container logs: the read failed: {e}");
                    self.failed(settings, container);
                }
            },
            Err(CopyError::Store(e)) => match e.kind {
                // Another writer moved the cursor: the next round reads it again.
                OutputErrorKind::Conflict => {}
                OutputErrorKind::Invalid => {
                    tracing::warn!(container = %container.name, "container logs: not archived, the store refuses it: {e}");
                    self.failures.remove(&container);
                    self.done.insert(container);
                }
                _ => {
                    tracing::warn!(container = %container.name, "container logs: the store failed: {e}");
                    self.failed(settings, container);
                }
            },
        }
    }

    /// Counts a failed read of `container`, and from the fifth in a row sets when it may be read again.
    fn failed(&mut self, settings: &ArchiveSettings, container: Container) {
        let failures = self.failures.entry(container).or_insert(Failures { count: 0, not_before: Instant::now() });
        failures.count += 1;
        if failures.count >= FAILURES_BEFORE_BACKOFF {
            failures.not_before = Instant::now() + settings.backoff(failures.count);
        }
    }
}

/// Reads the log of `name` from the stored cursor to a short page, appending each page that holds lines, or to the cap;
/// whether the stored log is cut.
async fn read(
    runtime: Arc<dyn ContainerRuntime>,
    store: Arc<dyn OutputStore>,
    name: String,
    page_lines: u32,
    cap: LogCap,
) -> Result<bool, CopyError> {
    let mut copy = LogCopy::open(&*runtime, &*store, &name, page_lines, cap).await.map_err(CopyError::Store)?;
    loop {
        match copy.page().await? {
            Copied::More => {}
            Copied::Drained => return Ok(false),
            Copied::Cut => return Ok(true),
        }
    }
}
