//! The container actor (ADR 0057): a reconciled external resource. A message only records what should be true and
//! arms a poll; one armed poll at a time asks the runtime what is true, takes one step toward the goal, saves it and
//! arms the next. The container's name is the settings' prefix plus the actor's key, so a step that runs again finds
//! the container instead of making a second one. Runtime errors count in the state and back off; they never fail a
//! turn. A turn that is cut off at its time limit does fail, and the poll's retry policy runs it again; the last
//! attempt makes no call and ends the job or arms a new poll, as a poll that failed for good would be lost.

pub(crate) mod text;
mod wire;

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::limits::storable_text;
use cicada::store::Message;
use cicada::time::{self, MAX_INSTANT, Timestamp};
use cicada::turn::TurnError;
use cicada_actors::ReplyTo;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use wire::{
    ContainerEnd, ContainerEnded, ContainerMsg, ContainerProgress, ContainerState, EndTarget, FailureKind, Goal,
    InvalidContainer, Outcome, OutputsReport, Phase,
};

use crate::dirs::MAKE;
use crate::paths::path_parts;
use crate::store_log::{Copied, CopyError, LogAmount, LogCap, LogCopy};
use crate::{
    ContainerError, ContainerRuntime, ContainerSpec, ContainerStatus, CopyDir, CopyFile, CopyLimits, ErrorKind, Label,
    NetworkSpec, OUT_OF_MEMORY, OutputError, OutputErrorKind, OutputStore, SECRET_FILES_LOST, SkippedFile,
};

/// The longest container name, prefix and key together; the output store's name rule too.
pub(crate) const MAX_NAME_LENGTH: usize = 200;

/// The environment variable that gives the program its progress file, when its `Start` names a `progressType`.
const PROGRESS_ENV: &str = "CICADA_PROGRESS_FILE";

/// The most bytes of a progress file read; a longer one is skipped.
const MAX_PROGRESS_BYTES: u64 = 64 * 1024;

/// The most log pages one collecting turn reads into the store.
const LOG_PAGES_PER_TURN: usize = 20;

/// The lines of each log page a collecting turn reads: 20 pages of 500, so at most 10 000 lines per turn.
const LOG_PAGE_LINES: u32 = 500;

/// The failed tries of one collecting step, timeouts included, after which the next try sends the end without a copy.
const COLLECT_TRIES: u32 = 3;

/// The most starts of one container whose secret files did not arrive. A node that dies at that moment costs one start;
/// a Docker behind a proxy that drops the stream loses every one.
const LOST_STARTS: u32 = 5;

/// The label with the number of the start, from the second on, of a container that is made again because its secret
/// files never arrived. The number is on the container and not in the actor's state, so no poll, error or node resets
/// it.
const START_LABEL: &str = "cicada.container.start";

/// The header of the poll that starts a container which an earlier poll made, with all of its inputs: [`FIRST`] or
/// [`AGAIN`]. It is on the message and not in the actor's state: any other poll that takes its place, and a node of
/// before 0.43.0, which does not know it, goes through the create step again, which puts the inputs in again.
const START_HEADER: &str = "cicada-container-start";

/// The [`START_HEADER`] of the poll that the create step arms.
const FIRST: &str = "first";

/// The [`START_HEADER`] of the poll that takes the place of a [`FIRST`] one that waited longer than [`UNHEARD`]. It
/// starts the container however long it waited itself, so that a node that is always full starts it too.
const AGAIN: &str = "again";

/// How long a `Stop` may go unheard before a start: the create step leaves the start to the next turn when it took this
/// long, as with a pull, and a start that waited this long for its own turn lets the messages behind it go first. Short
/// of it a container starts in the turn that made it, as each turn more waits for the other turns of a full node.
const UNHEARD: Duration = Duration::from_secs(1);

/// The longest wait for a store's answer that only completes a report. The actor cannot see its turn's limit, which may
/// be the node's; when the wait was too long for it, the try after [`COLLECT_TRIES`] cut-off ones waits so for the last
/// time, and the one after that not at all.
const STORE_WAIT: Duration = Duration::from_secs(2);

/// Why a collection that a `Remove` ended has no outputs. A pending end with this report is finished by the next poll.
const REMOVED: &str = "a Remove ended the collection";

/// The skipped entries an [`OutputsReport`] lists.
const FIRST_SKIPPED: usize = 10;

/// The label the container actor puts on every container it creates, with its settings' prefix as the value, after
/// the job's [`spec`](ContainerJob::spec), which cannot drop or change it. The [`LogArchiver`](crate::LogArchiver)
/// finds a job's containers by it, and the actor checks it before it adopts, starts, reads, stops or removes a
/// container of its name.
pub const PREFIX_LABEL: &str = "cicada.container.prefix";

/// Why a started container that is gone ended.
const WENT_MISSING: &str = "the container went missing";

/// Why the actor of `prefix` leaves the container `name` alone. The removal finds a taken name by this text in the
/// saved end: with another text, the ends saved before the change would lose another job's outputs.
pub(crate) fn name_taken(name: &str, prefix: &str) -> String {
    format!(
        "the container name {name} is taken: the container that has it does not carry the label {PREFIX_LABEL}={prefix}"
    )
}

/// Whether `end` or its report says that another job's container took the name, by `taken`, the text of
/// [`name_taken`]: what the runtime and the store have under the name can then be that job's.
pub(crate) fn lost_name(end: &ContainerEnd, taken: &str) -> bool {
    let report = end.outputs.as_ref().and_then(|outputs| outputs.error.as_ref());
    end.reason.ends_with(taken) || report.is_some_and(|error| error.contains(taken))
}

/// The version of Cicada's part of every container job's contract (ADR 0100): its messages, [`ContainerMsg`], and its
/// state, [`ContainerState`], besides the host's request. It is the base version of each container job type, next to
/// the host's [`ContainerJob::VERSION`]. Cicada raises it in the release that changes that part, so such a release does
/// not ask any host to raise its own number; a host never needs to. 2 since 0.42.0, which added the state's
/// [`name`](ContainerState::name), [`started_at`](ContainerState::started_at) and
/// [`ended_at`](ContainerState::ended_at).
pub const CONTAINER_VERSION: u32 = 2;

/// A container job: a host-named actor type whose actors each run one container, built from a small typed request.
///
/// ```
/// use cicada::prelude::*;
/// use cicada_containers::{Container, ContainerJob, ContainerSpec};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
/// struct Test {
///     /// The commit to test.
///     commit: String,
/// }
///
/// /// No Clone and no Debug needed: a job holds what builds its specs, such as a secret store.
/// struct Tests;
///
/// impl ContainerJob for Tests {
///     const TYPE: &'static str = "ci.tests";
///     type Request = Test;
///
///     fn spec(&self, name: &str, test: &Test) -> Result<ContainerSpec, String> {
///         let mut spec = ContainerSpec::new(name, "rust:1");
///         spec.command = Some(vec!["cargo".into(), "test".into()]);
///         spec.env.insert("COMMIT".into(), test.commit.clone());
///         Ok(spec)
///     }
/// }
///
/// let container = Container::<Tests>::named("t1");
/// assert_eq!(container.address()?.as_str(), "ci.tests/t1");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait ContainerJob: Send + Sync + 'static {
    /// The type name of the actors, chosen by the host.
    const TYPE: &'static str;
    /// The version of the host's part of the type, 1 to 2³¹−1: [`Actor::VERSION`] of the job type, with the rule
    /// written there. Raise it when [`Request`](Self::Request) changes, so that a node with the new code takes the type
    /// over; Cicada's part has its own number, [`CONTAINER_VERSION`].
    const VERSION: u32 = 1;
    /// The request of one container, fixed at its create and kept in its state; its schema is part of the contract.
    type Request: Serialize + DeserializeOwned + JsonSchema + Send + Sync + 'static;
    /// The maximum duration of one turn of these actors, their [`Actor::MAX_TURN`]: one hour by default, so that the
    /// pull of a large image fits. It wins over the node's default and over `--max-turn`; `None` keeps the node's
    /// default. Zero is refused when the type is registered.
    ///
    /// Two turns are long. The create step pulls a missing image, creates the container, makes its folders and copies
    /// its inputs in, all in one turn, so a `Stop` waits until the pull is done, and the container is then not started;
    /// a stop waits up to the settings' [`stop_grace`](ContainerSettings::stop_grace) in one turn. A limit of your own
    /// must be above both: a pull that is cut off starts again.
    ///
    /// With a store ([`ContainerActor::with_store`]), one turn at the end copies the job's
    /// [`outputs`](Self::outputs) folder out and into the store, and each turn before it stores up to 10 000 log
    /// lines: set the limit above the time a copy of the folder's byte limit takes too.
    ///
    /// A turn past the limit is cut off and does not count as a runtime error: the poll's own retry policy runs the
    /// step again, up to 6 times in all, waiting 1 to 32 s; every step is safe to repeat, and a container the cut-off
    /// step made is found, not made again. After 6 failed tries the container ends `failed` with the kind
    /// `runtimeErrors` and a reason that names the step and the limit, and stays until `Remove`. Two steps differ:
    ///
    /// - A collecting step gives up after 3 failed tries: the next makes no copy and no log read, and sends the end
    ///   with its own outcome, the failures and the last error in [`outputs`](crate::OutputsReport::error), and the
    ///   counts of what the store holds. The counts are 0 when the store does not answer either.
    /// - A removal, of the container, its networks or its stored outputs, keeps trying without limit: 6 failed tries
    ///   count as one error, with a warning in the log, and the next poll comes after the backoff.
    ///
    /// The limit is not part of the contract.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada_containers::{ContainerActor, ContainerJob, ContainerSpec};
    /// # use serde::{Deserialize, Serialize};
    /// use std::time::Duration;
    ///
    /// # #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
    /// # struct Test {}
    /// struct Tests;
    ///
    /// impl ContainerJob for Tests {
    ///     const TYPE: &'static str = "ci.tests";
    ///     const MAX_TURN: Option<Duration> = Some(Duration::from_secs(3 * 3600)); // 80 GB over a slow line
    ///     type Request = Test;
    ///
    ///     fn spec(&self, name: &str, _: &Test) -> Result<ContainerSpec, String> {
    ///         Ok(ContainerSpec::new(name, "rust:1"))
    ///     }
    /// }
    ///
    /// assert_eq!(<ContainerActor<Tests> as Actor>::MAX_TURN, Some(Duration::from_secs(3 * 3600)));
    /// ```
    const MAX_TURN: Option<Duration> = Some(Duration::from_secs(60 * 60));

    /// The absolute path of the progress file in the container; `/tmp/cicada-progress` by default. When the container's
    /// `Start` names a `progressType`, the actor sets `CICADA_PROGRESS_FILE` to it in the spec, after the job's
    /// [`spec`](Self::spec), which cannot change it, reads the file at each poll while the container runs and once
    /// when it ends, and sends its text to the end's target as a [`ContainerProgress`] each time it changed. A path
    /// that is relative, has a `..` part or names no file ends the container `failed` with the kind `notStarted`
    /// before anything is made. Progress is best effort: a missing file, one over 64 KiB or not a regular file, and a
    /// failed read send nothing and are not runtime errors.
    ///
    /// The program writes the file whole: to a temporary name in the same folder, then renamed onto the path, as a file
    /// read while it is written can come back half written (the next poll corrects it).
    ///
    /// The file is read with [`copy_out`](ContainerRuntime::copy_out), which cannot see a tmpfs: with a read-only root
    /// file system and a tmpfs on `/tmp`, set this to a path on a volume.
    const PROGRESS_FILE: &'static str = "/tmp/cicada-progress";

    /// Whether a new container starts with an empty output store ([`ContainerActor::with_store`]); on. When there is no
    /// container of its name yet, the job's first step removes what the store has under that name
    /// ([`OutputStore::remove`]), before it builds the spec and makes the container, or ends a job that was stopped
    /// before that. So a job made again under an old key does not show the log and the files of the old one. A container
    /// that is there already is adopted and keeps what is stored. A store error a retry can cure counts and backs off
    /// as a runtime error does.
    ///
    /// Turn it off when the host itself stores something under a container's name before the start, and then never use
    /// a key twice.
    const CLEAR_STORE: bool = true;

    /// The spec of the container `name` for `request`, built at each create, so secrets never reach the store. The
    /// actor sets the spec's name to `name` whatever it returns. An `Err` ends the container `failed` with its text and
    /// the kind `notStarted`, and nothing is made. It is sync: load what it needs before the actor runs.
    ///
    /// A create step first inspects the container: one an earlier step started, whose commit was lost, is adopted
    /// without calling `spec` or [`inputs`](Self::inputs), so a refusal now never ends a running container.
    fn spec(&self, name: &str, request: &Self::Request) -> Result<ContainerSpec, String>;

    /// How long the container of `request` may run before it is stopped and ends `timedOut`, given the settings'
    /// [`timeout`](ContainerSettings::timeout) as `settings`, which it returns by default; `None` is no limit. Asked
    /// once, when the container starts: the deadline, capped at the largest instant, is saved then and never moves,
    /// also when the settings or this method change later. An adopted container gets a fresh deadline, counted from
    /// its adoption.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada_containers::{ContainerJob, ContainerSpec};
    /// # use serde::{Deserialize, Serialize};
    /// use std::time::Duration;
    ///
    /// #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
    /// struct Run {
    ///     /// The run's own limit in seconds, or the settings' when none.
    ///     limit: Option<u64>,
    /// }
    ///
    /// struct Runs;
    ///
    /// impl ContainerJob for Runs {
    ///     const TYPE: &'static str = "factory.run";
    ///     type Request = Run;
    ///
    ///     fn spec(&self, name: &str, _: &Run) -> Result<ContainerSpec, String> {
    ///         Ok(ContainerSpec::new(name, "alpine:3"))
    ///     }
    ///
    ///     fn timeout(&self, run: &Run, settings: Option<Duration>) -> Option<Duration> {
    ///         run.limit.map(Duration::from_secs).or(settings)
    ///     }
    /// }
    ///
    /// let ten = Some(Duration::from_secs(10));
    /// assert_eq!(Runs.timeout(&Run { limit: Some(3) }, ten), Some(Duration::from_secs(3)));
    /// assert_eq!(Runs.timeout(&Run { limit: None }, ten), ten);
    /// ```
    fn timeout(&self, request: &Self::Request, settings: Option<Duration>) -> Option<Duration> {
        let _ = request;
        settings
    }

    /// The folders and files the container `name` gets for `request` before it starts; none by default. Like
    /// [`spec`](Self::spec) it is sync and built at each create, after the spec, and never stored, so secrets never
    /// reach the store.
    ///
    /// The actor creates the container, makes the folders ([`make_dirs`](ContainerRuntime::make_dirs)), then writes the
    /// files ([`copy_in`](ContainerRuntime::copy_in)), then starts it, so a file can go into a fresh folder. The step
    /// first inspects the container and adopts one past `Created` without building the inputs, so they go in only
    /// while it is missing or `Created`. A step that runs again on one still `Created` puts them in again, which is
    /// safe: nothing that exists is made again, and the same files are written. Without inputs the step calls only
    /// `inspect`, `create` and `start`. When all that took a second or more, as with a pull, the start is a step of its
    /// own: it builds the inputs once more, for the secret files, and writes no others.
    ///
    /// The container ends `failed` with the kind `notStarted`, before anything is made, for an `Err`, with its text;
    /// for a path that is relative, has a `..` part or names no file; and for a file at a folder's path or above it
    /// (dirs `/a/b`, file `/a`), as writing it would replace the folder and what is in it. Paths are compared without
    /// empty and `.` parts, so `/out/.` and `/out` are one. It ends so too when the runtime refuses an input
    /// (`InvalidSpec`), finds a file where a folder is asked (`Conflict` while the container is still `Created`), or
    /// has no `make_dirs` (`Unsupported`); the created container is then
    /// [removed](ContainerSettings::remove_on_end). Any other runtime error, `Other` too, counts and backs off, and the
    /// next poll puts the inputs in again.
    ///
    /// Files of the actor's output store, such as an earlier container's outputs, go into [`Inputs::stored`]: the
    /// actor reads each with [`read_file`](OutputStore::read_file) after the spec and the inputs are built and before
    /// anything is made, pulled or ensured, and writes it with the other files, with mode `0o644`. A file the store no
    /// longer holds, one of another size than the job names, a store that refuses the name or path (`Invalid`), and an
    /// actor without a store end the container `failed` as `notStarted`, naming the file (and both sizes); any other
    /// store error counts as a runtime error and backs off. The files pass through the node's memory at each create.
    ///
    /// Put files on the container's own file system, not on a volume: they go when the container is removed, while a
    /// named volume outlives it. A tmpfs is refused, as it is mounted only at start.
    ///
    /// Secret files that must never land on disk go into [`Inputs::secret_files`] instead: with any, the actor sets
    /// [`secret_files`](ContainerSpec::secret_files) on the job's spec and starts the container with
    /// [`start_with_files`](ContainerRuntime::start_with_files), which writes them onto a tmpfs of the spec before the
    /// command runs. Every start builds the inputs again for them, as they are never stored, so the container never
    /// runs without them. The container ends `failed` as `notStarted` when the runtime refuses
    /// them (`InvalidSpec`, such as a file outside every tmpfs) or cannot give them (`Unsupported`).
    ///
    /// A container whose secret files never arrived, as when the node died between the start and the write, is made
    /// again, with the spec and the inputs built again, a new deadline and nothing in the store: its command never ran.
    /// That needs a runtime that is certain of it ([`SECRET_FILES_LOST`]); any other end is the container's own. Each
    /// such start waits longer before the next, and after 5 the container ends `failed` as `notStarted`. The number is
    /// on the container, in the label `cicada.container.start`.
    fn inputs(&self, name: &str, request: &Self::Request) -> Result<Inputs, String> {
        let _ = (name, request);
        Ok(Inputs::default())
    }

    /// The output folder of the container of `request`, copied into the actor's store at its end; none by default.
    /// Asked in the turn that copies, by an actor with a store ([`ContainerActor::with_store`]). An actor without one
    /// copies nothing, and the folder goes with the container at its end: under
    /// [`remove_on_end`](ContainerSettings::remove_on_end) it warns once in the log when a job declares outputs.
    ///
    /// At an end the container ran for, the actor first stores the rest of its log, then copies this folder out
    /// ([`copy_out`](ContainerRuntime::copy_out), with its limits) and puts each file into the store, and the end
    /// carries what was stored and skipped in [`ContainerEnd::outputs`]. Without an outputs folder only the log is
    /// stored, and the counts are 0. A path that is relative, has a `..` part or names no file ends the collection at
    /// once with the error in the report; the end keeps its outcome.
    ///
    /// The copy holds the files in memory, at most [`max_bytes`](CopyLimits::max_bytes) per collecting container:
    /// size the limits against the node's concurrency. It reads at most [`max_read`](CopyLimits::max_read) bytes,
    /// skipped files included, so a huge file stops it there.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada_containers::{ContainerJob, ContainerSpec, Outputs};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
    /// # struct Test {}
    /// struct Tests;
    ///
    /// impl ContainerJob for Tests {
    ///     const TYPE: &'static str = "ci.tests";
    ///     type Request = Test;
    ///
    ///     fn spec(&self, name: &str, _: &Test) -> Result<ContainerSpec, String> {
    ///         Ok(ContainerSpec::new(name, "rust:1"))
    ///     }
    ///
    ///     fn outputs(&self, _: &Test) -> Option<Outputs> {
    ///         Some(Outputs::new("/work/out")) // at most 64 MiB in 1000 files
    ///     }
    /// }
    ///
    /// let outputs = Tests.outputs(&Test {}).unwrap();
    /// assert_eq!((outputs.limits.max_files, outputs.limits.max_bytes), (1000, 64 * 1024 * 1024));
    /// assert_eq!(outputs.limits.max_read, 256 * 1024 * 1024);
    /// ```
    fn outputs(&self, request: &Self::Request) -> Option<Outputs> {
        let _ = request;
        None
    }

    /// The networks the actor owns for the container of `request`: none by default. Like [`spec`](Self::spec) it is
    /// sync and built from the request at each create and each removal. The spec attaches the container to them
    /// ([`Networking::Attach`](crate::Networking::Attach)).
    ///
    /// The create step ensures each ([`ensure_network`](ContainerRuntime::ensure_network)) after it built the spec and
    /// the inputs and before it creates the container; a step that runs again ensures them again, which is safe. An
    /// `Unsupported`, `InvalidSpec` or `Conflict` (a runtime without isolated networks, such as Docker before 28; a
    /// network of that name with other flags; Docker's address pools used up) ends the container `failed` as
    /// `notStarted` at once with the runtime's message, and nothing is created; any other error counts and backs off.
    ///
    /// After the actor removed the container, at its end or for a `Remove`, it removes each
    /// ([`remove_network`](ContainerRuntime::remove_network)). Several containers may share one, such as the
    /// containers of one run: a network another of them still runs on stays (`InUse`), and one already gone is
    /// `Absent`, neither an error, so the last of them removes it. The container's own removal keeps trying; once it is
    /// gone, a network's removal counts its errors from 0, and at the settings'
    /// [`max_errors`](ContainerSettings::max_errors) the actor logs a warning naming the network, leaves it to the
    /// operator, and ends `Removed`. The job's networks share that one count: with several, each network after the
    /// first to reach the maximum gets one try, and a warning when it fails. (An agent run's container and its door own
    /// one network each.)
    ///
    /// A job that ends before it got all its networks, such as after an `ensure_network` that answered `Conflict` (a
    /// network of that name with other flags), leaves them alone at its end. A `Remove` you send still removes each
    /// network of these names that no running container uses: name each network uniquely per owner, such as after its
    /// run, so the name is never another's.
    ///
    /// The networks come from the request, so they are the host's part of the contract: a host that adds them to a
    /// request raises its own [`VERSION`](Self::VERSION), as for any change of its request, and [`CONTAINER_VERSION`]
    /// stays, as the actor's messages and state do not change.
    fn networks(&self, request: &Self::Request) -> Vec<NetworkSpec> {
        let _ = request;
        Vec::new()
    }
}

/// The output folder of a container and the limits of its copy, from [`ContainerJob::outputs`]. Make it with
/// [`Outputs::new`] and set the limits by name.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outputs {
    /// The absolute path of the folder, or of one file, in the container.
    pub path: String,
    /// The limits of the copy: 1000 entries and 64 MiB kept, 256 MiB read, by default.
    pub limits: CopyLimits,
}

impl Outputs {
    /// The folder `path`, with at most 1000 entries and 64 MiB kept, reading at most 256 MiB.
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into(), limits: CopyLimits::new(1000, 64 * 1024 * 1024) }
    }
}

/// The folders and files of a container, from [`ContainerJob::inputs`]: put in between its create and its start, the
/// folders first, and the secret files given at its start. Make it with [`Inputs::default`] and push to the lists.
/// `Debug` shows no file contents.
///
/// ```
/// use cicada_containers::{CopyDir, CopyFile, Inputs};
///
/// let mut inputs = Inputs::default();
/// let mut out = CopyDir::new("/out");
/// out.mode = 0o777;
/// inputs.dirs.push(out);
/// inputs.files.push(CopyFile::new("/in/config.json", "{}"));
/// let mut token = CopyFile::new("/run/secrets/token", "s3cret");
/// token.mode = 0o400;
/// inputs.secret_files.push(token);
/// assert!(!format!("{inputs:?}").contains("{}"));
/// assert!(!format!("{inputs:?}").contains("s3cret"));
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inputs {
    /// The folders to make, each with its mode when it is missing.
    pub dirs: Vec<CopyDir>,
    /// The files to write, after the folders.
    pub files: Vec<CopyFile>,
    /// The secret files, written onto a tmpfs of the container at its start by
    /// [`start_with_files`](ContainerRuntime::start_with_files): each in the folder of a tmpfs of the spec, at most 16
    /// of at most 64 KiB.
    pub secret_files: Vec<CopyFile>,
    /// Files of the actor's output store ([`ContainerActor::with_store`]), such as another container's outputs, read
    /// before anything is made and written with the other files, each with mode `0o644`. Not what is stored under this
    /// container's own name: that is removed first ([`ContainerJob::CLEAR_STORE`]).
    pub stored: Vec<StoredCopy>,
}

/// A file of the container actor's output store to copy into a container, in [`Inputs::stored`]: the store's file
/// `path` of the container `outputs`, of `bytes` bytes, written at `to`.
///
/// ```
/// use cicada_containers::{Inputs, StoredCopy};
///
/// let mut inputs = Inputs::default();
/// inputs.stored.push(StoredCopy::new("ci-build-7", "/out/report.json", "/in/report.json", 1234));
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoredCopy {
    /// The container whose stored files hold it, its key in the store.
    pub outputs: String,
    /// Its path in the store.
    pub path: String,
    /// Its absolute path in the container.
    pub to: String,
    /// Its size, which the stored file must have.
    pub bytes: u64,
}

impl StoredCopy {
    /// The stored file `path` of `outputs`, of `bytes` bytes, copied to `to`.
    pub fn new(outputs: impl Into<String>, path: impl Into<String>, to: impl Into<String>, bytes: u64) -> Self {
        Self { outputs: outputs.into(), path: path.into(), to: to.into(), bytes }
    }
}

/// Checks the inputs of the container `name` before anything is made: every path parsed by the shared path rule, and
/// no file at a folder's path or above it, as `copy_in` would replace the folder. The reason is the runtime's for a
/// path the rule refuses. The runtime checks the rest of the rules of a secret file at the start.
fn check_inputs(name: &str, inputs: &Inputs) -> Result<(), String> {
    let mut dirs = Vec::with_capacity(inputs.dirs.len());
    for dir in &inputs.dirs {
        dirs.push((dir, path_parts(MAKE, name, &dir.path).map_err(|e| e.to_string())?));
    }
    let stored = inputs.stored.iter().map(|copy| copy.to.as_str());
    for path in inputs.files.iter().map(|file| file.path.as_str()).chain(stored) {
        let parts = path_parts("copy into", name, path).map_err(|e| e.to_string())?;
        if let Some((dir, _)) = dirs.iter().find(|(_, dir)| dir.starts_with(&parts)) {
            return Err(format!(
                "the file {path} is at or above the folder {}: writing it would replace the folder",
                dir.path
            ));
        }
    }
    for file in &inputs.secret_files {
        path_parts("start", name, &file.path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The container actor of the job `J` keyed `key`, `<J::TYPE>/<key>`: a typed ref whose one string is the key. It needs
/// no `Clone` or `Debug` of `J`.
#[derive(Serialize, Deserialize)]
#[serde(transparent, bound = "")]
pub struct Container<J> {
    /// The key: the end of the container's name. Never reuse it for another job, also after a delete, as a new actor
    /// adopts the old container and its end.
    pub key: String,
    #[serde(skip)]
    job: PhantomData<fn() -> J>,
}

impl<J> Container<J> {
    /// The container actor keyed `key`.
    pub fn named(key: impl Into<String>) -> Self {
        Self { key: key.into(), job: PhantomData }
    }
}

impl<J> Clone for Container<J> {
    fn clone(&self) -> Self {
        Self::named(self.key.clone())
    }
}

impl<J: ContainerJob> fmt::Debug for Container<J> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.address() {
            Ok(address) => f.debug_tuple("Container").field(&address.as_str()).finish(),
            Err(_) => f.debug_tuple("Container").field(&self.key).finish(),
        }
    }
}

impl<J: ContainerJob> ActorRef for Container<J> {
    const TYPE: &'static str = J::TYPE;
    type Message = ContainerMsg;
}

/// The settings of a container actor type, the host's: changed without touching actors, though a saved deadline does
/// not move. Make them with [`ContainerSettings::new`] and set the other fields by name.
///
/// ```
/// use std::time::Duration;
/// use cicada_containers::ContainerSettings;
///
/// let mut settings = ContainerSettings::new("ci-")?;
/// settings.timeout = Some(Duration::from_secs(600));
/// assert_eq!(settings.poll_interval, Duration::from_secs(2));
/// assert!(ContainerSettings::new("-ci").is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerSettings {
    /// The start of every container's name, before the key: a letter or digit first, then only `A-Za-z0-9_.-`. Give
    /// each job its own, and none that starts another's names: `ci-` with the key `build-7` and `ci-build-` with the
    /// key `7` name one container, and the job that comes second ends `failed` as `notStarted`.
    pub prefix: String,
    /// The time between polls of a running container, and the base of the backoff after an error; 2 s. Keep it
    /// positive.
    pub poll_interval: Duration,
    /// The longest wait between polls after errors; 60 s.
    pub max_backoff: Duration,
    /// The runtime errors in a row that end a container without an end `failed`; 10. The removal of the container
    /// keeps trying; that of one of its job's [`networks`](ContainerJob::networks) stops at it with a warning. While
    /// the outputs are collected, they send the pending end with its outcome and the error in its report, with a
    /// warning in the log. The deletion of stored outputs keeps trying past it. The first error in a row is always a
    /// warning in the log.
    pub max_errors: u32,
    /// How long a container may run before it is stopped and ends `timedOut`; none. The default of
    /// [`ContainerJob::timeout`], which can change it per request.
    pub timeout: Option<Duration>,
    /// How long a stop waits before it kills the container; 10 s. It runs inside one turn.
    pub stop_grace: Duration,
    /// The most lines of output an end keeps; 200.
    pub log_lines: u32,
    /// The most bytes of output an end keeps, after the lines; 16 KiB.
    pub log_bytes: usize,
    /// The most lines of a container's log to keep in the actor's store ([`ContainerActor::with_store`]); 100,000. At
    /// this or at [`stored_log_bytes`](Self::stored_log_bytes), whichever comes first, the actor stops reading the log,
    /// marks the stored one as [`cut`](crate::LogEnd::cut) and goes on to the end, which says so in
    /// [`log_cut`](OutputsReport::log_cut). The stored log holds the first lines; the end's
    /// [`logs`](ContainerEnd::logs) hold the last. A [`LogArchiver`](crate::LogArchiver) on the same store has settings
    /// of its own.
    pub stored_log_lines: u64,
    /// The most bytes of text of a container's log to keep in the store; 64 MiB. A line that does not fit whole is not
    /// stored.
    ///
    /// Both also bound what the actor reads of the log from the container's end on, counted as the runtime gives it: a
    /// store of your own may drop lines, and they count here too. Past either, the stored log is cut as well. What a
    /// [`LogArchiver`](crate::LogArchiver) read before the end does not count.
    pub stored_log_bytes: u64,
    /// How long a container's stored outputs stay in the actor's store after its removal; none: kept until the host
    /// deletes them. Either way a new container of the same name empties the store under it first
    /// ([`ContainerJob::CLEAR_STORE`]).
    ///
    /// With a store ([`ContainerActor::with_store`]), the step that removes the container saves the time of the
    /// deletion, now plus this, capped at the largest instant, and the actor deletes them then with
    /// [`OutputStore::remove`]. The saved time decides: changing or unsetting this later does not move it. Zero
    /// deletes them in the poll after the removal.
    ///
    /// The removal saves no time when the end or its outputs report says that another job's container took the name,
    /// as what the store holds under that name can be the other job's. A name taken after the end was recorded, or
    /// after the last failed try of a collection, is in neither: the deletion then takes the other job's outputs too.
    pub output_retention: Option<Duration>,
    /// Whether the actor removes a container and its job's [`networks`](ContainerJob::networks) at its end, without a
    /// `Remove`; on. A later `Remove` changes nothing. These ends remove it, once they are recorded and sent:
    ///
    /// - the container ran, and what is kept of it is in the end and the store. The end has the tail of its log. With a
    ///   store ([`ContainerActor::with_store`]) the log up to its cap ([`stored_log_lines`](Self::stored_log_lines),
    ///   [`stored_log_bytes`](Self::stored_log_bytes)) and the job's [`outputs`](ContainerJob::outputs) are in it, so
    ///   [`OutputsReport::error`] is none. **The rest of a log that was cut at the cap goes with the container**, but
    ///   for the tail. A log that [`logs`](ContainerRuntime::logs) can never read (`Unsupported`) does not keep the
    ///   container, and of a runtime without [`logs_since`](ContainerRuntime::logs_since) the tail is enough. Without a
    ///   store the tail is all that is kept: the job's outputs folder goes with the container;
    /// - the container never started, as it could not (`notStarted`) or as the job was stopped after it was made
    ///   (`stopped`), and the job had got its networks or has none.
    ///
    /// After any other end it stays until `Remove`, with its networks: `runtimeErrors`, where it may still run,
    /// `missing`, outputs that were not all collected, and a log whose tail could not be read and that is not whole in
    /// the store, so also one that was cut. So do the networks of a job that was stopped before its container was
    /// created, also when an earlier try had made them.
    /// Files the collection skipped go with the container. Turn the setting off to inspect ended containers by hand, or
    /// when something else reads them after the end: every container then stays until `Remove`.
    pub remove_on_end: bool,
}

impl ContainerSettings {
    /// The defaults, with names that start with `prefix`. Fails unless it starts with a letter or a digit and holds
    /// only `A-Za-z0-9_.-`.
    pub fn new(prefix: impl Into<String>) -> Result<Self, InvalidContainer> {
        let prefix = prefix.into();
        if !valid_name(&prefix) {
            return Err(InvalidContainer(format!(
                "the prefix {prefix:?} must start with a letter or a digit and hold only A-Za-z0-9_.-"
            )));
        }
        Ok(Self {
            prefix,
            poll_interval: Duration::from_secs(2),
            max_backoff: Duration::from_secs(60),
            max_errors: 10,
            timeout: None,
            stop_grace: Duration::from_secs(10),
            log_lines: 200,
            log_bytes: 16 * 1024,
            stored_log_lines: LogCap::DEFAULT.lines,
            stored_log_bytes: LogCap::DEFAULT.bytes,
            output_retention: None,
            remove_on_end: true,
        })
    }

    /// The name of the container keyed `key`, or why there is none.
    fn name(&self, key: &str) -> Result<String, String> {
        name_of(&self.prefix, key)
    }

    /// The wait before the next poll after `errors` errors in a row: the interval doubled per error, at most
    /// `max_backoff`.
    fn backoff(&self, errors: u32) -> Duration {
        1u32.checked_shl(errors)
            .and_then(|factor| self.poll_interval.checked_mul(factor))
            .map_or(self.max_backoff, |wait| wait.min(self.max_backoff))
    }
}

/// The name of the container keyed `key` of the actor of `prefix`, or why there is none.
pub(crate) fn name_of(prefix: &str, key: &str) -> Result<String, String> {
    let name = format!("{prefix}{key}");
    if !valid_name(&name) || name.len() > MAX_NAME_LENGTH {
        return Err(format!(
            "the key {key:?} cannot name a container: {name:?} must start with a letter or a digit, hold only \
             A-Za-z0-9_.- and have at most {MAX_NAME_LENGTH} characters"
        ));
    }
    Ok(name)
}

/// True for a name Docker takes: a letter or digit first, then only `A-Za-z0-9_.-`.
fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// The retry policy of every poll: the ready-made actors' shared one, 7 attempts, exponential from 1 s to 32 s. The end
/// message has it too.
fn retry_policy() -> RetryPolicy {
    let backoff = Backoff::exponential(Duration::from_secs(1), 2.0, Duration::from_secs(32)).expect("a valid backoff");
    RetryPolicy::new(7, backoff).expect("a valid retry policy")
}

/// The report of a collection that stopped for `error`. The store says whether the stored log of `name` is cut and which
/// files it holds, those stored before the error; it has `wait` for that. The counts are 0 when it cannot say, with a
/// warning in the log and no other error, so that a store that is down does not hold up the end. It checks no label: when
/// it is unknown whose container has the name, the count can include files of another job that took it.
async fn uncollected(store: &dyn OutputStore, name: &str, error: &str, wait: Duration) -> OutputsReport {
    let mut report = OutputsReport::failed(error);
    let (cut, files) = tokio::join!(log_cut(store, name, wait), tokio::time::timeout(wait, store.files(name)));
    report.log_cut = cut;
    match files {
        Ok(Ok(files)) => {
            report.stored = u32::try_from(files.len()).unwrap_or(u32::MAX);
            report.bytes = files.iter().fold(0u64, |sum, file| sum.saturating_add(file.size));
        }
        Ok(Err(e)) => {
            let error = text::one_line(&e.to_string());
            tracing::warn!(container = name, error, "the stored outputs could not be counted");
        }
        Err(_) => tracing::warn!(container = name, "the stored outputs could not be counted: the store hangs"),
    }
    report
}

/// Whether the stored log of `name` is cut; false when the store cannot say, or not within `wait`.
async fn log_cut(store: &dyn OutputStore, name: &str, wait: Duration) -> bool {
    let end = tokio::time::timeout(wait, store.log_end(name)).await;
    end.is_ok_and(|end| end.is_ok_and(|end| end.cut))
}

/// The container actor type of the job `J`, under `J::TYPE`, with its runtime and settings.
///
/// Each poll takes one step for its goal and phase: for run, a new container is inspected and adopted when an earlier
/// step started it, else built by the job's spec, its job's [`networks`](ContainerJob::networks) ensured, created,
/// given the job's inputs and started, while a container of that name without the actor's [`PREFIX_LABEL`] is
/// another's, never adopted, stopped or removed, and ends this one `failed` with the kind `notStarted`; a started one
/// is inspected until it ends (started again while created, made again when its secret files never arrived, stopped at
/// its deadline); for stop or remove before the
/// end, it is stopped and inspected, and ends `stopped`, or `timedOut` past its deadline; for remove after the end,
/// which the settings' [`remove_on_end`](ContainerSettings::remove_on_end) asks for by itself, it is removed, and then
/// its job's networks. `ImageNotFound` and `InvalidSpec` from `create`, `InvalidSpec` from
/// `start`, `InvalidSpec` or `Unsupported` from `start_with_files` (secret files, [`Inputs::secret_files`]), and
/// `Unsupported`, `InvalidSpec` or `Conflict` from `ensure_network` end it `failed` at once, with the kind
/// `notStarted`. Any other runtime error counts in a row and delays the next poll by the interval doubled per error, up
/// to the maximum; at the maximum errors in a row a container without an end ends `failed` with the kind
/// `runtimeErrors`. So does one whose poll failed 6 times, such as at the turn limit
/// ([`MAX_TURN`](ContainerJob::MAX_TURN)).
///
/// When it took a second or more to make the container, as with a pull, the next poll starts it. A `Stop` or `Remove`
/// that arrived meanwhile is handled before that poll: the container is then never started, and ends `stopped`. On a
/// full node that poll waits behind all work that was due before it: with a queue of long pulls, containers that are
/// made can stay unstarted until those pulls are done. A higher concurrency, or an image that is there, avoids it. When
/// the poll waited longer than a second, the messages that arrived by then go first, and one more poll, at the back of
/// the queue, starts the container. A turn does not see its mailbox, so the start still comes before
/// a `Stop` that arrives while that last poll waits, and before one that waits behind the poll that makes the container
/// in less than a second: that container starts, and is stopped by the next turn.
///
/// Limit: a start refused with another error kind, such as `Other`, counts as an error, and the end comes from a later
/// inspect, as `runtimeEnded` when the runtime reports the container `Failed`: a status bears no mark of a refused
/// start.
///
/// With a store ([`with_store`](Self::with_store)), an end the container ran for (`exited`, `failed` as
/// `runtimeEnded` or `outOfMemory`, `stopped`, `timedOut`) is first held as pending in the phase
/// [`Collecting`](Phase::Collecting); the next polls store the rest of its log, up to the settings' cap, and its job's
/// outputs, and the poll that
/// finishes records the end with its [`outputs`](ContainerEnd::outputs) and sends it. With an
/// [`output_retention`](ContainerSettings::output_retention) too, the removal saves when the stored outputs are
/// deleted, and a poll then deletes them; the actor's own record stays.
///
/// Every node that can claim these actors must reach the same daemon: pin them with a claim owner when only some do
/// (ADR 0052). A create's image pull, a stop's grace and an output copy run inside one turn and its maximum duration,
/// the job's [`MAX_TURN`](ContainerJob::MAX_TURN) or else the node's default.
///
/// Its polls, its end and its progress messages carry the correlation id of the turn that sends them, so they carry
/// that of the message that last armed the poll: the `Start` or `StartWithReply`, or a later `Stop`, `Remove`,
/// `Check`, `Start` or `StartWithReply`. A caller that needs the starter's id on the end gives its later messages to
/// the job the same correlation id.
pub struct ContainerActor<J> {
    pub(crate) job: J,
    pub(crate) runtime: Arc<dyn ContainerRuntime>,
    pub(crate) settings: ContainerSettings,
    pub(crate) store: Option<Arc<dyn OutputStore>>,
    /// Whether the warning about outputs without a store was logged.
    warned: AtomicBool,
}

impl<J: ContainerJob> ContainerActor<J> {
    /// The actor type of `job`, on `runtime`, with `settings`, and without a store.
    pub fn new(job: J, runtime: Arc<dyn ContainerRuntime>, settings: ContainerSettings) -> Self {
        Self { job, runtime, settings, store: None, warned: AtomicBool::new(false) }
    }

    /// This actor type with `store`: at an end the container ran for, the actor stores the rest of its log and its
    /// job's [`outputs`](ContainerJob::outputs) there, keyed by the container's name, before it records and sends the
    /// end (ADR 0066). The store may be the one a [`LogArchiver`](crate::LogArchiver) of the same prefix writes: the
    /// guarded append stores each line once.
    ///
    /// The collection runs in the actor's own turns, so a slow copy holds up only its own container. A runtime or
    /// store error a retry can cure counts as a runtime error and backs off; at the settings' maximum in a row the end
    /// is sent with its outcome and the error in its report. A `Start` during the collection gets the end when it is
    /// done, and so does a `Stop`, as the container has stopped already. A `Remove` during the collection ends it: the
    /// next poll sends the end with that in its report, and the container is removed. One sent before the container
    /// ended collects first.
    ///
    /// The store keeps what the actor put there until the host deletes it, or, with the settings'
    /// [`output_retention`](ContainerSettings::output_retention), until the actor deletes it that long after the
    /// container's removal. An actor deleted before then leaves its outputs in the store: call
    /// [`OutputStore::remove`] with the container's name when deleting it, or let the store expire them. A new
    /// container under the same name starts with an empty store ([`ContainerJob::CLEAR_STORE`]).
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada_containers::{ContainerActor, ContainerJob, ContainerSettings, ContainerSpec, FakeRuntime};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
    /// # struct Test {}
    /// # struct Tests;
    /// # impl ContainerJob for Tests {
    /// #     const TYPE: &'static str = "ci.tests";
    /// #     type Request = Test;
    /// #     fn spec(&self, name: &str, _: &Test) -> Result<ContainerSpec, String> {
    /// #         Ok(ContainerSpec::new(name, "rust:1"))
    /// #     }
    /// # }
    /// use std::sync::Arc;
    /// use cicada_containers::MemoryOutputStore;
    ///
    /// let store = Arc::new(MemoryOutputStore::new());
    /// let actor = ContainerActor::new(Tests, Arc::new(FakeRuntime::new()), ContainerSettings::new("ci-")?)
    ///     .with_store(store);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn with_store(mut self, store: Arc<dyn OutputStore>) -> Self {
        self.store = Some(store);
        self
    }
}

type ContainerTurn<J> = Turn<ContainerActor<J>>;

impl<J: ContainerJob> Actor for ContainerActor<J> {
    type Ref = Container<J>;
    type State = ContainerState<J::Request>;
    const MAX_TURN: Option<Duration> = J::MAX_TURN;
    const VERSION: u32 = J::VERSION;
    const BASE_VERSION: u32 = CONTAINER_VERSION;

    async fn handle(&self, turn: &mut ContainerTurn<J>, message: ContainerMsg) -> HandlerResult {
        match message {
            ContainerMsg::Start { to, message_type, progress_type } => {
                // Code sends skip the schema: a type the state decoder refuses would make the state unreadable.
                wire::check_type("messageType", &message_type).map_err(HandlerError::permanent)?;
                if let Some(progress_type) = &progress_type {
                    wire::check_type("progressType", progress_type).map_err(HandlerError::permanent)?;
                }
                if turn.state().reply.is_some() {
                    return Err(HandlerError::permanent(
                        "this container's StartWithReply named a reply route: it takes no Start, as it has one caller",
                    ));
                }
                let target = EndTarget { to, message_type, progress_type };
                let state = turn.state_mut();
                if state.target.is_none() {
                    state.target = Some(target.clone());
                }
                if let Some(end) = state.end.clone() {
                    deliver(turn, &target, end).await?;
                }
                ask(turn, Goal::Run)
            }
            ContainerMsg::StartWithReply { reply } => {
                let state = turn.state_mut();
                if state.target.is_some() {
                    return Err(HandlerError::permanent(
                        "this container's Start named a target: it takes no StartWithReply, as a route has one caller",
                    ));
                }
                match &state.reply {
                    Some(saved) if *saved != reply => {
                        return Err(HandlerError::permanent(format!(
                            "this container replies to request {} of {}: it takes no other route, as it has one caller",
                            saved.request, saved.run
                        )));
                    }
                    Some(_) => {}
                    None => state.reply = Some(reply.clone()),
                }
                if let Some(end) = state.end.clone() {
                    answer(turn, &reply, &end).await?;
                }
                ask(turn, Goal::Run)
            }
            ContainerMsg::Stop => ask(turn, Goal::Stop),
            ContainerMsg::Remove => ask(turn, Goal::Remove),
            ContainerMsg::Check => rearm(turn),
            ContainerMsg::Poll => {
                if turn.state().armed.as_ref() != Some(&turn.message().id) {
                    return Ok(());
                }
                let state = turn.state_mut();
                state.armed = None;
                state.due = None;
                self.step(turn).await
            }
        }
    }
}

/// The progress type of the state's target, when its `Start` named one.
fn progress_type<R>(state: &ContainerState<R>) -> Option<&str> {
    state.target.as_ref()?.progress_type.as_deref()
}

/// True while a poll has something to do: a goal, not removed, and no end yet unless it is to be removed; or removed
/// with stored outputs waiting for their deletion.
fn work_left<R>(state: &ContainerState<R>) -> bool {
    if state.phase == Phase::Removed {
        return state.outputs_until.is_some();
    }
    state.goal.is_some() && (state.end.is_none() || state.goal == Some(Goal::Remove))
}

/// Moves the goal forward to `goal` and arms a poll at once, skipping a backoff; a goal asked again re-arms instead.
/// A `Remove` while the container is collecting also gives the pending end its report, which ends the collection at
/// that poll. A `Stop` does not: its sender cannot know that the container had just ended, and one just before collects
/// too.
fn ask<J: ContainerJob>(turn: &mut ContainerTurn<J>, goal: Goal) -> HandlerResult {
    let state = turn.state_mut();
    if state.goal.is_some_and(|current| current >= goal) {
        return rearm(turn);
    }
    state.goal = Some(goal);
    if goal == Goal::Remove
        && let Some(pending) = &mut state.pending
    {
        pending.outputs = Some(OutputsReport::failed(REMOVED));
    }
    if !work_left(state) {
        return Ok(());
    }
    let now = turn.current_time();
    arm(turn, now)
}

/// Replaces the armed poll with a fresh one due when it was, or at once when that passed or none is saved; nothing with
/// no work left.
fn rearm<J: ContainerJob>(turn: &mut ContainerTurn<J>) -> HandlerResult {
    if !work_left(turn.state()) {
        return Ok(());
    }
    let now = turn.current_time();
    let due = turn.state().due.filter(|due| *due > now).unwrap_or(now);
    arm(turn, due)
}

/// Cancels the armed poll and arms one due at `at`, with the shared retry policy. A `Poll` that ends `done` leaves no
/// outcome.
fn arm<J: ContainerJob>(turn: &mut ContainerTurn<J>, at: Timestamp) -> HandlerResult {
    let options = correlated(turn);
    arm_with(turn, at, options)
}

/// Arms a poll at once that finds the container made, with all of its inputs, and only has to start it, with `which` as
/// its [`START_HEADER`]. Its message comes after every message that was accepted by the time this turn commits, so a
/// `Stop` that came while the image was pulled is handled before the start.
fn arm_start<J: ContainerJob>(turn: &mut ContainerTurn<J>, which: &str) -> HandlerResult {
    let now = turn.current_time();
    let options = correlated(turn).header(START_HEADER, which);
    arm_with(turn, now, options)
}

/// Arms the poll of `options` as [`arm`] says.
fn arm_with<J: ContainerJob>(turn: &mut ContainerTurn<J>, at: Timestamp, options: SendOptions) -> HandlerResult {
    if let Some(old) = turn.state_mut().armed.take()
        && old != turn.message().id
    {
        turn.cancel(&old)?;
    }
    let options = options.at(at).retry(retry_policy()).retention(Retention::REMOVE_ON_DONE);
    let id = turn.send_self_with(ContainerMsg::Poll, options).map_err(HandlerError::permanent_from)?;
    let state = turn.state_mut();
    state.armed = Some(id);
    state.due = Some(at);
    Ok(())
}

/// Send options with the correlation id of the turn's message, if it has one.
fn correlated<J: ContainerJob>(turn: &ContainerTurn<J>) -> SendOptions {
    let mut options = SendOptions::new();
    options.correlation_id = turn.message().correlation_id.clone();
    options
}

/// Logs an error of `what` after which `actor` tries again: a warning for the first in a row, as the turn itself ends
/// well and nothing else says it, and a `debug` line for the next ones. Either is one line, whatever the error holds.
fn log_retry(actor: &ActorAddress, errors: u32, what: &str, error: &dyn fmt::Display) {
    let error = text::one_line(&error.to_string());
    if errors == 1 {
        tracing::warn!(%actor, "{what} failed; the container's actor tries again: {error}");
    } else {
        tracing::debug!(%actor, errors, "{what} failed again; the container's actor tries again: {error}");
    }
}

/// Logs that the container of `actor` ends `failed` because it was given up, for `reason`, on one line.
fn log_given_up(actor: &ActorAddress, reason: &str) {
    tracing::warn!(%actor, "the container ends failed: {}", text::one_line(reason));
}

/// Logs that the end of the container of `actor` went out without its outputs, for the last `error` of `errors`, on one
/// line. Call it once the end is recorded: a turn that is cut off before is tried again, and would log it twice.
fn log_uncollected(actor: &ActorAddress, errors: u32, error: &str) {
    let error = text::one_line(error);
    tracing::warn!(%actor, errors, error, "the outputs were not collected; the end goes out without them");
}

/// Arms the next poll `wait` from now.
fn arm_after<J: ContainerJob>(turn: &mut ContainerTurn<J>, wait: Duration) -> HandlerResult {
    let now = turn.current_time();
    let at = time::add(now, wait).ok().filter(|at| *at <= MAX_INSTANT).unwrap_or(MAX_INSTANT);
    arm(turn, at)
}

/// Sends `end` to `target`. A send the registry refuses is saved as undelivered, not an error, so a removal is never
/// blocked; a failed read of the registry fails the turn, to be tried again.
async fn deliver<J: ContainerJob>(turn: &mut ContainerTurn<J>, target: &EndTarget, end: ContainerEnd) -> HandlerResult {
    let payload = serde_json::to_value(ContainerEnded { key: turn.self_ref().key.clone(), end })?;
    let options = correlated(turn).retry(retry_policy());
    let sent = turn.send_raw(&target.to, &target.message_type, payload, options).await;
    delivered(turn, sent)
}

/// Sends `end` through the flow's `route` with the turn's correlation id and no retry policy of its own (ADR 0085), and
/// saves the result as [`deliver`] does.
async fn answer<J: ContainerJob>(
    turn: &mut ContainerTurn<J>,
    route: &ReplyTo<ContainerEnd>,
    end: &ContainerEnd,
) -> HandlerResult {
    let sent = route.send(turn, end).await;
    delivered(turn, sent)
}

/// Saves how the send of an end went: a refused send as undelivered, with its reason; a store error fails the turn.
fn delivered<J: ContainerJob>(turn: &mut ContainerTurn<J>, sent: Result<MessageId, TurnError>) -> HandlerResult {
    match sent {
        Ok(_) => turn.state_mut().undelivered = None,
        Err(e @ TurnError::Store(_)) => return Err(e.into()),
        Err(e) => turn.state_mut().undelivered = Some(text::reason(&e.to_string())),
    }
    Ok(())
}

/// True for the poll of the start step, which [`arm_start`] armed.
fn only_starts(message: &Message) -> bool {
    message.headers.contains_key(START_HEADER)
}

/// True for the poll of a start step that waited longer than [`UNHEARD`] for its turn, and is not the one that starts
/// all the same.
fn waited<J: ContainerJob>(turn: &ContainerTurn<J>) -> bool {
    let message = turn.message();
    message.headers.get(START_HEADER).is_some_and(|which| which != AGAIN)
        && time::between(message.deliver_at, turn.now()) > UNHEARD
}

/// True when a `Stop` can have gone unheard for [`UNHEARD`] since this step began: the step took that long, or an
/// earlier claim of its message was lost, with a node that may have pulled the image until then.
fn long_step<J: ContainerJob>(turn: &ContainerTurn<J>) -> bool {
    let message = turn.message();
    message.attempt > message.failures + 1 || time::between(turn.now(), turn.current_time()) >= UNHEARD
}

/// True for the last attempt of a message under its retry policy: a turn that fails now loses it.
fn last_attempt(message: &Message) -> bool {
    message.retry.as_ref().is_some_and(|policy| !policy.retries_after(message.failures + 1))
}

/// The error of the message's last failed attempt.
fn last_error(message: &Message) -> &str {
    message.last_error.as_deref().unwrap_or("unknown")
}

/// The status's exit code, when it has one.
fn exit_code(status: &ContainerStatus) -> Option<i64> {
    match status {
        ContainerStatus::Exited { code } => Some(*code),
        ContainerStatus::Failed { code, .. } => *code,
        _ => None,
    }
}

impl<J: ContainerJob> ContainerActor<J> {
    /// One step toward the goal, from the phase.
    async fn step(&self, turn: &mut ContainerTurn<J>) -> HandlerResult {
        let state = turn.state();
        let (Some(goal), phase) = (state.goal, state.phase) else {
            return Ok(());
        };
        if phase == Phase::Ended && goal != Goal::Remove {
            return Ok(());
        }
        let named = self.settings.name(&turn.self_ref().key);
        // Before anything is made, also in the last attempt: the attempts before it may have started the container.
        if phase == Phase::New
            && let Ok(name) = &named
        {
            turn.state_mut().name = Some(name.clone());
        }
        if last_attempt(turn.message()) {
            return self.cut_off(turn, goal, phase).await;
        }
        if phase == Phase::Removed {
            return self.expire(turn).await;
        }
        let name = match named {
            Ok(name) => name,
            // No container can have this name: nothing to remove.
            Err(_) if phase == Phase::Ended => {
                turn.state_mut().phase = Phase::Removed;
                return Ok(());
            }
            // The prefix changed since the end: nothing to collect from.
            Err(reason) if phase == Phase::Collecting => {
                return self.record_pending(turn, OutputsReport::failed(&reason)).await;
            }
            Err(reason) => return self.refuse(turn, reason, Log::unseen(phase)).await,
        };
        match (goal, phase) {
            (_, Phase::Collecting) => self.collect(turn, &name).await,
            (Goal::Run, Phase::New) => self.create(turn, &name).await,
            (Goal::Run, _) => self.follow(turn, &name).await,
            (_, Phase::Ended) => self.remove(turn, &name).await,
            _ => self.stop(turn, &name).await,
        }
    }

    /// The last attempt of a poll whose others all failed, most likely cut off at the turn limit in a call that does
    /// not return. It calls neither the runtime nor the store, as nothing would arm the next poll if it were cut off
    /// too. A container without an end ends `failed` as `runtimeErrors`, with a warning in the log; a pending end goes
    /// out without its outputs, with a warning too, and a removal counts one error and goes on with a new poll.
    async fn cut_off(&self, turn: &mut ContainerTurn<J>, goal: Goal, phase: Phase) -> HandlerResult {
        let failures = turn.message().failures;
        let last = last_error(turn.message()).to_owned();
        let step = match (goal, phase) {
            (_, Phase::Collecting) => {
                let report = OutputsReport::failed(&format!("the collection failed {failures} times; last: {last}"));
                self.record_pending(turn, report).await?;
                log_uncollected(turn.self_address(), failures, &last);
                return Ok(());
            }
            (_, Phase::Ended | Phase::Removed) => {
                let what = if phase == Phase::Ended { "the container and its networks" } else { "the stored outputs" };
                let key = turn.self_ref().key.clone();
                let state = turn.state_mut();
                state.errors = state.errors.saturating_add(1);
                let errors = state.errors;
                let message = "a removal failed in every attempt of its poll; it keeps trying";
                let error = text::one_line(&last);
                tracing::warn!(key, what, failures, errors, error, "{message}");
                return arm_after(turn, self.settings.backoff(errors));
            }
            (Goal::Run, Phase::New) if only_starts(turn.message()) => "the start of the container",
            (Goal::Run, Phase::New) => "the create step, which pulls the image and starts the container,",
            (Goal::Run, Phase::Started) => "the check of the running container",
            (Goal::Stop | Goal::Remove, Phase::New | Phase::Started) => "the stop",
        };
        let mut reason = format!("{step} failed {failures} times; last: {last}");
        if last == "timeout" {
            reason.push_str(&match J::MAX_TURN {
                Some(limit) => format!(", past the job's MAX_TURN of {}", time::format_duration(limit)),
                None => ", past the node's turn limit".to_owned(),
            });
        }
        log_given_up(turn.self_address(), &reason);
        self.fail(turn, FailureKind::RuntimeErrors, None, reason, Log::Lost).await
    }

    /// Whether the container `name` is this actor's own, by its prefix label; `None` when there is none.
    async fn owns(&self, name: &str) -> Result<Option<bool>, ContainerError> {
        self.runtime.has_label(name, &Label::new(PREFIX_LABEL, &self.settings.prefix)).await
    }

    /// Removes what an earlier container of the name `name` left in the store, for a job that has no container yet: the
    /// old log's cursor, or its cut, would hold up the new log. Nothing with the job's `CLEAR_STORE` off.
    async fn empty_store(&self, name: &str) -> Result<(), OutputError> {
        let (true, Some(store)) = (J::CLEAR_STORE, &self.store) else { return Ok(()) };
        match store.remove(name).await {
            // A name the store refuses has nothing stored.
            Err(e) if e.kind != OutputErrorKind::Invalid => Err(e),
            _ => Ok(()),
        }
    }

    /// Adopts a container an earlier step started; else removes what the store has under its name when there is no
    /// container yet, builds the spec and the inputs, creates the container, puts the inputs in, starts it and sets the
    /// deadline. One whose secret files never arrived is as none: the runtime's create makes it again.
    ///
    /// After a [`long_step`] it arms a poll for the start instead, so that a `Stop` that came meanwhile is seen before
    /// it. That poll only starts a container that is still `Created`, and leaves everything else to a new create step,
    /// as its own retry must not take a container without its inputs for a whole one.
    async fn create(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        if waited(turn) {
            return arm_start(turn, AGAIN);
        }
        let status = match self.runtime.inspect(name).await {
            Ok(status) => status,
            Err(e) => return self.error(turn, e).await,
        };
        let only_start = only_starts(turn.message());
        let mut lost = 0;
        let missing = if status == ContainerStatus::Missing {
            true
        } else {
            match self.owns(name).await {
                // Its command never ran.
                Ok(Some(true)) if status.lost_secret_files() => match self.lost_starts(name).await {
                    Ok(LOST_STARTS..) => return self.start_again(turn, name).await,
                    Ok(_) if only_start => {
                        let now = turn.current_time();
                        return arm(turn, now);
                    }
                    Ok(starts) => {
                        lost = starts;
                        true
                    }
                    Err(e) => return self.error(turn, e).await,
                },
                // Started by an earlier run of this step, whose commit was lost: its spec and inputs are not built again.
                Ok(Some(true)) if status != ContainerStatus::Created => return self.started(turn),
                Ok(Some(true)) if only_start => {
                    return match self.secret_files(turn, name) {
                        Ok(secret_files) => self.start_made(turn, name, &secret_files).await,
                        Err(reason) => self.refuse(turn, reason, Log::Never).await,
                    };
                }
                // Its inputs may not be in yet.
                Ok(Some(true)) => false,
                // Removed since the inspect.
                Ok(None) => true,
                Ok(Some(false)) => return self.taken(turn, name).await,
                Err(e) => return self.error(turn, e).await,
            }
        };
        if missing && only_start {
            let gone = format!("the container {name} was removed before its start");
            return self.error(turn, ContainerError::new(ErrorKind::Conflict, gone)).await;
        }
        if missing && let Err(e) = self.empty_store(name).await {
            return self.count(turn, "the output store", &e).await;
        }
        let request = &turn.state().request;
        let progress = progress_type(turn.state()).is_some();
        let networks = self.job.networks(request);
        let built = self.job.spec(name, request).and_then(|spec| {
            let inputs = self.job.inputs(name, request)?;
            check_inputs(name, &inputs)?;
            if progress {
                path_parts("copy out of", name, J::PROGRESS_FILE).map_err(|e| e.to_string())?;
            }
            Ok((spec, inputs))
        });
        let (mut spec, mut inputs) = match built {
            Ok(built) => built,
            Err(reason) => return self.refuse(turn, reason, Log::Nothing).await,
        };
        // Before anything is made, so a stored file that is gone pulls and makes nothing.
        match self.read_stored(&inputs.stored).await {
            Ok(files) => inputs.files.extend(files),
            Err(Unread::Refused(reason)) => return self.refuse(turn, reason, Log::Nothing).await,
            Err(Unread::Store(error)) => return self.count(turn, "the output store", &error).await,
        }
        spec.name = name.to_owned();
        // After the job's spec, so a job cannot drop it: the log archiver finds the containers by it.
        spec.labels.insert(PREFIX_LABEL.to_owned(), self.settings.prefix.clone());
        spec.labels.remove(START_LABEL);
        if lost > 0 {
            spec.labels.insert(START_LABEL.to_owned(), (lost + 1).to_string());
        }
        // After the job's spec too, so the program finds the file the actor reads.
        if progress {
            spec.secret_env.remove(PROGRESS_ENV);
            spec.env.insert(PROGRESS_ENV.to_owned(), J::PROGRESS_FILE.to_owned());
        }
        if !inputs.secret_files.is_empty() {
            spec.secret_files = true;
        }
        for network in &networks {
            if let Err(e) = self.runtime.ensure_network(network).await {
                // A runtime without isolated networks, other flags under that name, or used-up address pools.
                if matches!(e.kind, ErrorKind::Unsupported | ErrorKind::InvalidSpec | ErrorKind::Conflict) {
                    return self.refuse(turn, e.to_string(), Log::Nothing).await;
                }
                return self.error(turn, e).await;
            }
        }
        if let Err(e) = self.runtime.create(&spec).await {
            return match e.kind {
                ErrorKind::ImageNotFound | ErrorKind::InvalidSpec => self.refuse(turn, e.to_string(), Log::Never).await,
                // Another job made a container of this name since the inspect; any other conflict is tried again.
                ErrorKind::Conflict => match self.owns(name).await {
                    Ok(Some(false)) => self.refuse(turn, name_taken(name, &self.settings.prefix), Log::Never).await,
                    _ => self.error(turn, e).await,
                },
                _ => self.error(turn, e).await,
            };
        }
        // A container removed since the inspect makes the copies fail with `Conflict`, which `refused` inspects.
        if !inputs.dirs.is_empty()
            && let Err(e) = self.runtime.make_dirs(name, &inputs.dirs).await
        {
            return self.refused(turn, name, e, true).await;
        }
        if !inputs.files.is_empty()
            && let Err(e) = self.runtime.copy_in(name, &inputs.files).await
        {
            return self.refused(turn, name, e, false).await;
        }
        if long_step(turn) {
            return arm_start(turn, FIRST);
        }
        self.start_made(turn, name, &inputs.secret_files).await
    }

    /// Starts the made container `name` with its secret files and sets the deadline.
    async fn start_made(&self, turn: &mut ContainerTurn<J>, name: &str, secret_files: &[CopyFile]) -> HandlerResult {
        if let Err(e) = self.start(name, secret_files).await {
            return self.start_failed(turn, e, !secret_files.is_empty()).await;
        }
        self.started(turn)
    }

    /// The secret files of the container `name`. They are never stored: built again for each start, so that it never
    /// runs without them.
    fn secret_files(&self, turn: &ContainerTurn<J>, name: &str) -> Result<Vec<CopyFile>, String> {
        let inputs = self.job.inputs(name, &turn.state().request)?;
        check_inputs(name, &inputs)?;
        Ok(inputs.secret_files)
    }

    /// Goes back to the create step for a container whose secret files never arrived, after the backoff: its command
    /// never ran. At [`LOST_STARTS`] it ends `failed` as `notStarted`.
    async fn start_again(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        let starts = match self.lost_starts(name).await {
            Ok(starts) => starts,
            Err(e) => return self.error(turn, e).await,
        };
        if starts >= LOST_STARTS {
            let reason = format!("{SECRET_FILES_LOST} in {starts} starts");
            log_given_up(turn.self_address(), &reason);
            return self.refuse(turn, reason, Log::Never).await;
        }
        let state = turn.state_mut();
        state.phase = Phase::New;
        state.deadline = None;
        state.started_at = None;
        state.errors = 0;
        log_retry(turn.self_address(), starts, "the start of the container", &SECRET_FILES_LOST);
        arm_after(turn, self.settings.backoff(starts))
    }

    /// How many starts lost their secret files, the one of the container `name` last: the number in its
    /// [`START_LABEL`], and 1 without one.
    async fn lost_starts(&self, name: &str) -> Result<u32, ContainerError> {
        for starts in 2..=LOST_STARTS {
            if self.runtime.has_label(name, &Label::new(START_LABEL, starts.to_string())).await? == Some(true) {
                return Ok(starts);
            }
        }
        Ok(1)
    }

    /// The files of `stored`, each read from the store and checked against its size, to be written with mode `0o644`.
    async fn read_stored(&self, stored: &[StoredCopy]) -> Result<Vec<CopyFile>, Unread> {
        if stored.is_empty() {
            return Ok(Vec::new());
        }
        let Some(store) = &self.store else {
            return Err(Unread::Refused("the job names stored files, and the actor has no output store".to_owned()));
        };
        let mut files = Vec::with_capacity(stored.len());
        for copy in stored {
            let file = format!("the stored file {} of {}", copy.path, copy.outputs);
            let contents = match store.read_file(&copy.outputs, &copy.path).await {
                Ok(Some(read)) => read.contents,
                Ok(None) => return Err(Unread::Refused(format!("{file} is gone"))),
                Err(e) if e.kind == OutputErrorKind::Invalid => {
                    return Err(Unread::Refused(format!("{file} cannot be read: {e}")));
                }
                Err(e) => return Err(Unread::Store(e)),
            };
            let size = contents.len() as u64;
            if size != copy.bytes {
                return Err(Unread::Refused(format!("{file} is {size} bytes, not the {} the job names", copy.bytes)));
            }
            files.push(CopyFile::new(&copy.to, contents));
        }
        Ok(files)
    }

    /// Starts the container `name`, with `secret_files` when there are any.
    async fn start(&self, name: &str, secret_files: &[CopyFile]) -> Result<(), ContainerError> {
        if secret_files.is_empty() {
            self.runtime.start(name).await
        } else {
            self.runtime.start_with_files(name, secret_files).await
        }
    }

    /// Saves the container as started with its deadline from now, and arms the next poll.
    fn started(&self, turn: &mut ContainerTurn<J>) -> HandlerResult {
        if self.store.is_none()
            && self.settings.remove_on_end
            && self.job.outputs(&turn.state().request).is_some()
            && !self.warned.swap(true, Ordering::Relaxed)
        {
            let message = "the job declares outputs, but its actor has no output store: they go with the container at \
                           its end; add `with_store`, or turn `remove_on_end` off";
            tracing::warn!(job = J::TYPE, "{message}");
        }
        let now = turn.current_time();
        let timeout = self.job.timeout(&turn.state().request, self.settings.timeout);
        let deadline = timeout.map(|timeout| {
            time::add(now, timeout).ok().filter(|deadline| *deadline <= MAX_INSTANT).unwrap_or(MAX_INSTANT)
        });
        let state = turn.state_mut();
        state.phase = Phase::Started;
        state.errors = 0;
        state.deadline = deadline;
        state.started_at = Some(now);
        arm_after(turn, self.settings.poll_interval)
    }

    /// Handles `error` from a start, `with_files` when of `start_with_files`: ends the container `failed` as
    /// `notStarted` for `InvalidSpec`, and for `Unsupported` with files (a runtime without the call), else counts it.
    async fn start_failed(
        &self,
        turn: &mut ContainerTurn<J>,
        error: ContainerError,
        with_files: bool,
    ) -> HandlerResult {
        if error.kind == ErrorKind::InvalidSpec || (with_files && error.kind == ErrorKind::Unsupported) {
            return self.refuse(turn, error.to_string(), Log::Never).await;
        }
        self.error(turn, error).await
    }

    /// Inspects a started container: follows it while it runs, stops it at its deadline, and records its end. The
    /// container is checked to be the actor's own before it is started or read. A running one is read only for its
    /// progress: without a progress type it is not checked, as that is a call more in every poll.
    async fn follow(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        let status = match self.runtime.inspect(name).await {
            Ok(status) => status,
            Err(e) => return self.error(turn, e).await,
        };
        let status = match status {
            ContainerStatus::Missing => status,
            ContainerStatus::Running if progress_type(turn.state()).is_none() => status,
            _ => match self.owns(name).await {
                Ok(Some(true)) => status,
                Ok(Some(false)) => return self.taken(turn, name).await,
                Ok(None) => ContainerStatus::Missing,
                Err(e) => return self.error(turn, e).await,
            },
        };
        match status {
            ContainerStatus::Running | ContainerStatus::Created => {
                if status == ContainerStatus::Created {
                    let secret_files = match self.secret_files(turn, name) {
                        Ok(files) => files,
                        Err(reason) => return self.refuse(turn, reason, Log::Never).await,
                    };
                    if let Err(e) = self.start(name, &secret_files).await {
                        return self.start_failed(turn, e, !secret_files.is_empty()).await;
                    }
                }
                turn.state_mut().errors = 0;
                if status == ContainerStatus::Running {
                    self.progress(turn, name).await?;
                }
                let now = turn.current_time();
                if turn.state().deadline.is_some_and(|deadline| now >= deadline) {
                    turn.state_mut().goal = Some(Goal::Stop);
                    return arm(turn, now);
                }
                arm_after(turn, self.settings.poll_interval)
            }
            ContainerStatus::Failed { .. } if status.lost_secret_files() => self.start_again(turn, name).await,
            ContainerStatus::Exited { code } => {
                let Some(log) = self.logs(turn, name).await? else { return Ok(()) };
                self.last_progress(turn, name).await?;
                let reason = format!("exited with code {code}");
                self.end(turn, Outcome::Exited, None, Some(code), reason, log).await
            }
            ContainerStatus::Failed { code, reason } => {
                let Some(log) = self.logs(turn, name).await? else { return Ok(()) };
                self.last_progress(turn, name).await?;
                let kind = if reason == OUT_OF_MEMORY { FailureKind::OutOfMemory } else { FailureKind::RuntimeEnded };
                self.fail(turn, kind, code, reason, log).await
            }
            ContainerStatus::Missing => {
                self.fail(turn, FailureKind::Missing, None, WENT_MISSING.to_owned(), Log::Lost).await
            }
        }
    }

    /// Stops the container and records its end: `stopped`, or `timedOut` past its deadline; `stopped` without logs when
    /// it was made and never started, and when it is missing, as nothing was made or it is gone; when nothing was made,
    /// the store is emptied first, as before a create. Another's container of that name is left alone (`taken`).
    async fn stop(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        let status = match self.owns(name).await {
            Ok(Some(true)) => {
                if let Err(e) = self.runtime.stop(name, self.settings.stop_grace).await {
                    return self.error(turn, e).await;
                }
                match self.runtime.inspect(name).await {
                    Ok(status) => status,
                    Err(e) => return self.error(turn, e).await,
                }
            }
            Ok(Some(false)) => return self.taken(turn, name).await,
            Ok(None) => ContainerStatus::Missing,
            Err(e) => return self.error(turn, e).await,
        };
        if status == ContainerStatus::Missing {
            if turn.state().phase == Phase::New
                && let Err(e) = self.empty_store(name).await
            {
                return self.count(turn, "the output store", &e).await;
            }
            let reason = "stopped; no container was found".to_owned();
            let log = Log::unseen(turn.state().phase);
            return self.end(turn, Outcome::Stopped, None, None, reason, log).await;
        }
        if status == ContainerStatus::Created {
            let reason = "stopped before its start".to_owned();
            return self.end(turn, Outcome::Stopped, None, None, reason, Log::Never).await;
        }
        let Some(log) = self.logs(turn, name).await? else { return Ok(()) };
        self.last_progress(turn, name).await?;
        let now = turn.current_time();
        let (outcome, reason) = match turn.state().deadline {
            Some(deadline) if now >= deadline => {
                (Outcome::TimedOut, format!("ran past its deadline, {}", time::format_instant(deadline)))
            }
            _ => (Outcome::Stopped, "stopped".to_owned()),
        };
        self.end(turn, outcome, None, exit_code(&status), reason, log).await
    }

    /// Removes an ended container if it is the actor's own, then its job's networks; with a store and an output
    /// retention, saves when its stored outputs are deleted and arms a poll then. The container is gone from the
    /// runtime first, so no log archiver stores it again.
    async fn remove(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        let networks = self.job.networks(&turn.state().request);
        // A container gone already was removed by an earlier step whose network removal failed: its errors count on.
        match self.owns(name).await {
            Ok(Some(false) | None) => {}
            Ok(Some(true)) => {
                if let Err(e) = self.runtime.remove(name).await {
                    return self.error(turn, e).await;
                }
                turn.state_mut().errors = 0;
            }
            Err(e) => return self.error(turn, e).await,
        }
        for network in &networks {
            // `Removed`, `Absent`, or `InUse` by another container, which removes it after its own removal.
            let Err(e) = self.runtime.remove_network(&network.name).await else { continue };
            let state = turn.state_mut();
            state.errors = state.errors.saturating_add(1);
            let errors = state.errors;
            if errors < self.settings.max_errors {
                let what = format!("the removal of the network {}", network.name);
                log_retry(turn.self_address(), errors, &what, &e);
                return arm_after(turn, self.settings.backoff(errors));
            }
            let message = "the network was not removed; it is left to the operator";
            let error = text::one_line(&e.to_string());
            tracing::warn!(container = name, network = network.name, errors, error, "{message}");
        }
        self.removed(turn, name)
    }

    /// Saves the container as removed; with a store and an output retention, saves when its stored outputs are deleted
    /// and arms a poll then, but not when the end or its report says that another job has the name: what is stored
    /// under it can be that job's. Any other end does, `notStarted` too, as a host may have stored something under the
    /// name before the start.
    fn removed(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        let state = turn.state_mut();
        state.phase = Phase::Removed;
        state.errors = 0;
        let taken = name_taken(name, &self.settings.prefix);
        if state.end.as_ref().is_some_and(|end| lost_name(end, &taken)) {
            return Ok(());
        }
        let (Some(_), Some(retention)) = (&self.store, self.settings.output_retention) else { return Ok(()) };
        let now = turn.current_time();
        let until = time::add(now, retention).ok().filter(|until| *until <= MAX_INSTANT).unwrap_or(MAX_INSTANT);
        turn.state_mut().outputs_until = Some(until);
        arm(turn, until)
    }

    /// Deletes the stored outputs of a removed container once their saved time has come, and clears it; a poll before
    /// it arms one then. An error a retry can cure backs off without limit, with a warning for the first in a row; a
    /// name the store refuses, or an actor without a store, clears it with a warning, as nothing can be deleted.
    async fn expire(&self, turn: &mut ContainerTurn<J>) -> HandlerResult {
        let Some(until) = turn.state().outputs_until else { return Ok(()) };
        let now = turn.current_time();
        if now < until {
            return arm(turn, until);
        }
        let key = turn.self_ref().key.clone();
        let deleted = match (&self.store, self.settings.name(&key)) {
            (None, _) => Err("the actor has no output store".to_owned()),
            (Some(_), Err(reason)) => Err(reason),
            (Some(store), Ok(name)) => match store.remove(&name).await {
                Ok(()) => Ok(()),
                Err(e) if e.kind == OutputErrorKind::Invalid => Err(e.to_string()),
                Err(e) => {
                    let state = turn.state_mut();
                    state.errors = state.errors.saturating_add(1);
                    let errors = state.errors;
                    log_retry(turn.self_address(), errors, "the deletion of the stored outputs", &e);
                    return arm_after(turn, self.settings.backoff(errors));
                }
            },
        };
        if let Err(reason) = deleted {
            let reason = text::one_line(&reason);
            tracing::warn!(key, reason, "the stored outputs cannot be deleted; they stay in the store");
        }
        let state = turn.state_mut();
        state.outputs_until = None;
        state.errors = 0;
        Ok(())
    }

    /// The container's logs as stored, or `None` when they could not be read and the next poll is armed. A failure
    /// counts like any runtime error; at the maximum in a row the end gets `(no logs: …)` instead. `Unsupported` (a
    /// log the runtime can never read) gets `(no logs: …)` at once, not counted, as a retry cannot help.
    async fn logs(&self, turn: &mut ContainerTurn<J>, name: &str) -> Result<Option<Log>, HandlerError> {
        let text = match self.runtime.logs(name, self.settings.log_lines).await {
            Ok(text) => text,
            Err(e) if e.kind == ErrorKind::Unsupported => format!("(no logs: {e})"),
            Err(e) => {
                let state = turn.state_mut();
                state.errors = state.errors.saturating_add(1);
                if state.errors < self.settings.max_errors {
                    let errors = state.errors;
                    log_retry(turn.self_address(), errors, "the read of the log", &e);
                    arm_after(turn, self.settings.backoff(errors))?;
                    return Ok(None);
                }
                let error = text::one_line(&e.to_string());
                tracing::warn!(container = name, error, "the log was not read; the end goes out without it");
                return Ok(Some(Log::Unread(self.tail(&format!("(no logs: {e})")))));
            }
        };
        Ok(Some(Log::Read(self.tail(&text))))
    }

    /// The end of `text` as an end keeps it: within the settings' lines and bytes.
    fn tail(&self, text: &str) -> String {
        text::logs(text, self.settings.log_lines, self.settings.log_bytes)
    }

    /// Reads the progress file once more in the turn that records an end, without a store; with one, the turn that
    /// finishes the collection reads it.
    async fn last_progress(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        if self.store.is_some() {
            return Ok(());
        }
        self.progress(turn, name).await
    }

    /// Reads the progress file of the container `name` and sends its text to the target when it changed since the last
    /// progress sent, with the next `seq`; nothing without a `progressType`. A missing, skipped or unreadable file
    /// sends nothing and is not an error, and an empty text is sent only after one that was not. A send the registry
    /// refuses is not retried and still moves `seq` on; a failed read of the registry fails the turn, to be tried
    /// again.
    async fn progress(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        let Some((to, progress_type)) =
            turn.state().target.as_ref().and_then(|t| Some((t.to.clone(), t.progress_type.clone()?)))
        else {
            return Ok(());
        };
        let limits = CopyLimits::new(1, MAX_PROGRESS_BYTES);
        let Ok(out) = self.runtime.copy_out(name, J::PROGRESS_FILE, limits).await else { return Ok(()) };
        // A folder at the path gives the files below it: only the file at the path itself is progress.
        let Ok(parts) = path_parts("copy out of", name, J::PROGRESS_FILE) else { return Ok(()) };
        let path = format!("/{}", parts.join("/"));
        let Some(file) = out.files.into_iter().find(|file| file.path == path) else { return Ok(()) };
        let text = storable_text(&String::from_utf8_lossy(&file.contents));
        let hash: String = Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
        let state = turn.state_mut();
        if state.progress_hash.as_deref() == Some(hash.as_str()) || (state.progress_hash.is_none() && text.is_empty()) {
            return Ok(());
        }
        state.progress_seq = state.progress_seq.saturating_add(1);
        state.progress_hash = Some(hash);
        let seq = state.progress_seq;
        let payload = serde_json::to_value(ContainerProgress { key: turn.self_ref().key.clone(), seq, text })?;
        let options = correlated(turn).retry(retry_policy());
        match turn.send_raw(&to, &progress_type, payload, options).await {
            Ok(_) => {}
            Err(e @ TurnError::Store(_)) => return Err(e.into()),
            Err(e) => {
                let error = text::one_line(&e.to_string());
                tracing::warn!(container = name, seq, error, "the progress was not sent");
            }
        }
        Ok(())
    }

    /// Handles `error` from putting the inputs in, of `make_dirs` when `making`, else of `copy_in`: ends the container
    /// `failed` as `notStarted` for `InvalidSpec`, for `Unsupported` from `make_dirs` (a runtime without it, which a
    /// retry cannot help), and for `Conflict` while a new inspect still finds it `Created` (a file where a folder is
    /// asked); else counts it, `Other` too, as a passing daemon error must not end a job for good.
    async fn refused(
        &self,
        turn: &mut ContainerTurn<J>,
        name: &str,
        error: ContainerError,
        making: bool,
    ) -> HandlerResult {
        let refused = match error.kind {
            ErrorKind::InvalidSpec => true,
            ErrorKind::Unsupported => making,
            // The first inspect can be out of date: a container no longer `Created` is a runtime error.
            ErrorKind::Conflict => matches!(self.runtime.inspect(name).await, Ok(ContainerStatus::Created)),
            _ => false,
        };
        if refused {
            return self.refuse(turn, error.to_string(), Log::Never).await;
        }
        self.error(turn, error).await
    }

    /// Counts a runtime error and arms the next poll after the backoff; at the maximum in a row, a container without an
    /// end ends `failed` as `runtimeErrors`, while a removal keeps trying.
    async fn error(&self, turn: &mut ContainerTurn<J>, error: ContainerError) -> HandlerResult {
        self.count(turn, "the runtime", &error).await
    }

    /// Counts an error of `what`, the runtime or the output store, as [`error`](Self::error) does. The first in a row
    /// ([`log_retry`]) and the one that ends the container are warnings.
    async fn count(&self, turn: &mut ContainerTurn<J>, what: &str, error: &(dyn fmt::Display + Sync)) -> HandlerResult {
        let state = turn.state_mut();
        state.errors = state.errors.saturating_add(1);
        let errors = state.errors;
        let ends = errors >= self.settings.max_errors && state.end.is_none();
        let actor = turn.self_address();
        if ends {
            let reason = format!("{what} failed {errors} times in a row: {error}");
            log_given_up(actor, &reason);
            return self.fail(turn, FailureKind::RuntimeErrors, None, reason, Log::Lost).await;
        }
        log_retry(actor, errors, what, error);
        arm_after(turn, self.settings.backoff(errors))
    }

    /// Ends the container because another job's container has the name, which is left alone: as `notStarted` before the
    /// start, and after it as `missing`, as its own was removed from outside.
    async fn taken(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        let reason = name_taken(name, &self.settings.prefix);
        if turn.state().phase == Phase::New {
            return self.refuse(turn, reason, Log::Nothing).await;
        }
        self.fail(turn, FailureKind::Missing, None, format!("{WENT_MISSING}: {reason}"), Log::Lost).await
    }

    /// Ends the container `failed` as `notStarted` for `reason`, without code or logs: it never ran. `log` says whether
    /// the job had got its networks: `Never`, or `Nothing` before that.
    async fn refuse(&self, turn: &mut ContainerTurn<J>, reason: String, log: Log) -> HandlerResult {
        self.fail(turn, FailureKind::NotStarted, None, reason, log).await
    }

    /// Ends the container `failed` with `kind`.
    async fn fail(
        &self,
        turn: &mut ContainerTurn<J>,
        kind: FailureKind,
        code: Option<i64>,
        reason: String,
        log: Log,
    ) -> HandlerResult {
        self.end(turn, Outcome::Failed, Some(kind), code, reason, log).await
    }

    /// Ends the container. `kind` is set exactly for `failed`. With a store and an end the container ran for, the end
    /// is held as pending in the phase `Collecting` and a poll is armed at once; else it is recorded and sent now, and
    /// `log` says whether it removes the container.
    async fn end(
        &self,
        turn: &mut ContainerTurn<J>,
        outcome: Outcome,
        kind: Option<FailureKind>,
        code: Option<i64>,
        reason: String,
        log: Log,
    ) -> HandlerResult {
        let (ran, remove) = match &log {
            Log::Read(_) => (true, true),
            Log::Unread(_) => (true, false),
            Log::Never => (false, true),
            // Its networks, if any, are not this job's.
            Log::Nothing => (false, self.job.networks(&turn.state().request).is_empty()),
            Log::Lost => (false, false),
        };
        // The report of a pending end says that its log was not read, until the log is in the store.
        let unread = matches!(log, Log::Unread(_)) && self.store.is_some();
        let outputs = unread.then(|| OutputsReport::failed("the log was not read, and is not stored yet"));
        let logs = match log {
            Log::Read(tail) | Log::Unread(tail) => tail,
            Log::Never | Log::Nothing | Log::Lost => String::new(),
        };
        let end = ContainerEnd { outcome, code, kind, reason: text::reason(&reason), logs, outputs };
        if ran && self.store.is_some() {
            let state = turn.state_mut();
            state.pending = Some(end);
            state.phase = Phase::Collecting;
            state.errors = 0;
            let now = turn.current_time();
            return arm(turn, now);
        }
        self.record(turn, end, remove).await
    }

    /// Records `end`, sends it to the target or through the route in the same commit, and arms the removal when that is
    /// the goal: `remove` makes it so, under the settings' `remove_on_end`.
    async fn record(&self, turn: &mut ContainerTurn<J>, end: ContainerEnd, remove: bool) -> HandlerResult {
        let now = turn.current_time();
        let state = turn.state_mut();
        if remove && self.settings.remove_on_end {
            state.goal = Some(Goal::Remove);
        }
        state.pending = None;
        state.end = Some(end.clone());
        state.phase = Phase::Ended;
        state.errors = 0;
        state.ended_at = Some(now);
        if let Some(target) = state.target.clone() {
            deliver(turn, &target, end).await?;
        } else if let Some(route) = state.reply.clone() {
            answer(turn, &route, &end).await?;
        }
        if turn.state().goal == Some(Goal::Remove) {
            return arm(turn, now);
        }
        Ok(())
    }

    /// One collecting step: stores up to 20 pages of the rest of the log, and arms the next poll at once while more
    /// is left; once the log is drained or cut at the cap, copies the outputs into the store and finishes. An error a
    /// retry can cure counts and backs off; any other finishes with it in the report. Each step first checks that the
    /// container is still the actor's own, as its name can change hands between two of them: of another job's container
    /// nothing is read, and the pending end goes out with the taken name in its report. A pending end that has its
    /// report already, from a `Remove` meanwhile, finishes with that after the same check.
    async fn collect(&self, turn: &mut ContainerTurn<J>, name: &str) -> HandlerResult {
        let Some(store) = self.store.clone() else {
            // Saved by an actor with a store, now read by one without: the end goes out with nothing collected.
            return self.finish(turn, name, OutputsReport::failed("the actor has no output store")).await;
        };
        if turn.message().failures >= COLLECT_TRIES {
            return self.give_up(turn, &*store, name).await;
        }
        let owned = match self.owns(name).await {
            Ok(Some(false)) => {
                let error = name_taken(name, &self.settings.prefix);
                // What the store holds under the name can be the other job's, so nothing is counted.
                let mut report = OutputsReport::failed(&error);
                report.log_cut = log_cut(&*store, name, STORE_WAIT).await;
                return self.record_pending(turn, report).await;
            }
            // Gone: the reads below say so.
            Ok(Some(true) | None) => Ok(()),
            Err(e) => Err(Halt::runtime(e)),
        };
        let pending = turn.state().pending.as_ref().and_then(|pending| pending.outputs.as_ref());
        if owned.is_ok() && pending.is_some_and(|outputs| *outputs == OutputsReport::failed(REMOVED)) {
            let report = uncollected(&*store, name, REMOVED, STORE_WAIT).await;
            return self.finish(turn, name, report).await;
        }
        let mut read = LogAmount { lines: turn.state().log_lines_read, bytes: turn.state().log_bytes_read };
        let drained = match owned {
            Ok(()) => self.drain(&*store, name, &mut read).await,
            Err(halt) => Err(halt),
        };
        let state = turn.state_mut();
        (state.log_lines_read, state.log_bytes_read) = (read.lines, read.bytes);
        let collected = match drained {
            Ok(Drained::Stored) => {
                if let Some(pending) = &mut state.pending {
                    pending.outputs = None;
                }
                self.copy(turn, &*store, name).await
            }
            Ok(Drained::Cut) => {
                state.log_cut = true;
                self.copy(turn, &*store, name).await
            }
            Ok(Drained::Skipped) => self.copy(turn, &*store, name).await,
            Ok(Drained::More) => {
                state.errors = 0;
                let now = turn.current_time();
                return arm(turn, now);
            }
            Err(halt) => Err(halt),
        };
        let mut given_up = None;
        let report = match collected {
            Ok(report) => report,
            Err(Halt::End(error)) => uncollected(&*store, name, &error, STORE_WAIT).await,
            Err(Halt::Retry(error)) => {
                let state = turn.state_mut();
                state.errors = state.errors.saturating_add(1);
                let errors = state.errors;
                if errors < self.settings.max_errors {
                    log_retry(turn.self_address(), errors, "the collection of the outputs", &error);
                    return arm_after(turn, self.settings.backoff(errors));
                }
                let reason = format!("failed {errors} times in a row: {error}");
                given_up = Some((errors, error));
                uncollected(&*store, name, &reason, STORE_WAIT).await
            }
        };
        self.finish(turn, name, report).await?;
        if let Some((errors, error)) = given_up {
            log_uncollected(turn.self_address(), errors, &error);
        }
        Ok(())
    }

    /// Stores up to [`LOG_PAGES_PER_TURN`] pages of the log of `name` after the stored cursor with the guarded append,
    /// up to the settings' cap, and counts what it reads in `read`, which the same cap bounds. Another writer of the
    /// same store, such as a log archiver, moves the cursor: its `Conflict` reads it again.
    async fn drain(&self, store: &dyn OutputStore, name: &str, read: &mut LogAmount) -> Result<Drained, Halt> {
        let cap = LogCap { lines: self.settings.stored_log_lines, bytes: self.settings.stored_log_bytes };
        let copy = LogCopy::open(&*self.runtime, store, name, LOG_PAGE_LINES, cap).await;
        let mut copy = copy.map_err(Halt::store)?.bounded(read);
        for _ in 0..LOG_PAGES_PER_TURN {
            match copy.page().await {
                Ok(Copied::More) => {}
                Ok(Copied::Drained) => return Ok(Drained::Stored),
                Ok(Copied::Cut) => return Ok(Drained::Cut),
                Err(CopyError::Runtime(e)) if e.kind == ErrorKind::Unsupported => return Ok(Drained::Skipped),
                Err(CopyError::Runtime(e)) => return Err(Halt::runtime(e)),
                Err(CopyError::Store(e)) if e.kind == OutputErrorKind::Conflict => {
                    copy.reload().await.map_err(Halt::store)?;
                }
                Err(CopyError::Store(e)) => return Err(Halt::store(e)),
            }
        }
        Ok(Drained::More)
    }

    /// Copies the job's outputs of `name` out and puts each file into the store, in one turn; a file the store
    /// refuses (`Invalid`) is skipped with its reason. Counts 0 without an outputs folder.
    async fn copy(&self, turn: &ContainerTurn<J>, store: &dyn OutputStore, name: &str) -> Result<OutputsReport, Halt> {
        let Some(outputs) = self.job.outputs(&turn.state().request) else { return Ok(OutputsReport::default()) };
        let out = self.runtime.copy_out(name, &outputs.path, outputs.limits).await.map_err(Halt::runtime)?;
        let mut skipped = out.skipped;
        let (mut stored, mut bytes) = (0u32, 0u64);
        for file in &out.files {
            match store.put_file(name, file).await {
                Ok(()) => {
                    stored = stored.saturating_add(1);
                    bytes = bytes.saturating_add(file.contents.len() as u64);
                }
                Err(e) if e.kind == OutputErrorKind::Invalid => {
                    skipped.push(SkippedFile::new(&file.path, e.to_string()))
                }
                Err(e) => return Err(Halt::Retry(e.to_string())),
            }
        }
        Ok(OutputsReport {
            stored,
            bytes,
            skipped: u32::try_from(skipped.len()).unwrap_or(u32::MAX),
            first_skipped: (skipped.into_iter().take(FIRST_SKIPPED))
                .map(|s| SkippedFile::new(text::reason(&s.path), text::reason(&s.reason)))
                .collect(),
            error: None,
            log_cut: false,
        })
    }

    /// Records the pending end of a collecting step that failed [`COLLECT_TRIES`] times, timeouts included, and sends
    /// it: no copy, log read or progress read, which may be what failed; the report names the last error, says
    /// whether the stored log is cut and counts the files the store holds, none when it cannot list them. It waits for
    /// the store at most [`STORE_WAIT`], and not at all when it failed itself, so a store that hangs cannot hold up the
    /// end, whatever the turn's limit. It checks no label, so the count can include files of another job that took the
    /// name. A warning in the log says that the outputs were not collected.
    async fn give_up(&self, turn: &mut ContainerTurn<J>, store: &dyn OutputStore, name: &str) -> HandlerResult {
        let message = turn.message();
        let (failures, last) = (message.failures, last_error(message).to_owned());
        let error = format!("the collection failed {failures} times; last: {last}");
        let wait = if failures == COLLECT_TRIES { STORE_WAIT } else { Duration::ZERO };
        let report = uncollected(store, name, &error, wait).await;
        self.record_pending(turn, report).await?;
        log_uncollected(turn.self_address(), failures, &last);
        Ok(())
    }

    /// Reads the last progress, then records the pending end with `outputs` and sends it. The container is checked to
    /// be the actor's own right before the read, as a copy can take long and an actor without a store made no check.
    async fn finish(&self, turn: &mut ContainerTurn<J>, name: &str, outputs: OutputsReport) -> HandlerResult {
        if progress_type(turn.state()).is_some() && matches!(self.owns(name).await, Ok(Some(true))) {
            self.progress(turn, name).await?;
        }
        self.record_pending(turn, outputs).await
    }

    /// Records the pending end with `outputs` and sends it; every end of a collection comes here, so a log that an
    /// earlier poll cut is reported as cut also by one that asks no store. It removes the container when everything was
    /// collected: not when its log was not read, and not stored to its end either.
    async fn record_pending(&self, turn: &mut ContainerTurn<J>, mut outputs: OutputsReport) -> HandlerResult {
        outputs.log_cut |= turn.state().log_cut;
        let Some(mut end) = turn.state_mut().pending.take() else { return Ok(()) };
        let collected = outputs.error.is_none() && end.outputs.is_none();
        end.outputs = Some(outputs);
        self.record(turn, end, collected).await
    }
}

/// What an end knows of the container's log, which decides whether the end is collected into a store first and whether
/// it removes the container ([`remove_on_end`](ContainerSettings::remove_on_end)).
enum Log {
    /// The container ran, and this is the tail of its log, or `(no logs: …)` for a log the runtime can never read.
    Read(String),
    /// It ran, and its log could not be read: `(no logs: …)`. It stays, unless the collection stores the log.
    Unread(String),
    /// It never started, and the job had got its networks.
    Never,
    /// It never started, and the job may not have got its networks.
    Nothing,
    /// It may have run, and the runtime did not say or has it no more.
    Lost,
}

impl Log {
    /// The log of a container that was not found, or not looked for, in `phase`.
    fn unseen(phase: Phase) -> Self {
        if phase == Phase::New { Self::Nothing } else { Self::Lost }
    }
}

/// Why the stored files of a job's inputs were not read.
enum Unread {
    /// The container cannot start with them: it ends `notStarted` with this reason.
    Refused(String),
    /// The store failed: it counts as a runtime error.
    Store(OutputError),
}

/// How far a collecting step got with the log.
enum Drained {
    /// More pages are left for the next step.
    More,
    /// The store has all of it.
    Stored,
    /// The store has it up to the settings' cap.
    Cut,
    /// The runtime cannot read it in pages (`Unsupported`).
    Skipped,
}

/// Why a collecting step stopped early.
enum Halt {
    /// An error a retry can cure: it counts as a runtime error.
    Retry(String),
    /// An error a retry cannot cure: the collection finishes with it.
    End(String),
}

impl Halt {
    /// A runtime error: a bad path (`InvalidSpec`), a missing call (`Unsupported`) and a gone container (`Conflict`)
    /// end the collection; the others are retried.
    fn runtime(error: ContainerError) -> Self {
        match error.kind {
            ErrorKind::InvalidSpec | ErrorKind::Unsupported | ErrorKind::Conflict => Self::End(error.to_string()),
            _ => Self::Retry(error.to_string()),
        }
    }

    /// A store error of the log: `Invalid` ends the collection; the others are retried.
    fn store(error: OutputError) -> Self {
        match error.kind {
            OutputErrorKind::Invalid => Self::End(error.to_string()),
            _ => Self::Retry(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize, JsonSchema)]
    struct Nothing {}

    struct Plain;

    impl ContainerJob for Plain {
        const TYPE: &'static str = "test.plain";
        type Request = Nothing;

        fn spec(&self, name: &str, _: &Nothing) -> Result<ContainerSpec, String> {
            Ok(ContainerSpec::new(name, "alpine:3"))
        }
    }

    struct Slow;

    impl ContainerJob for Slow {
        const TYPE: &'static str = "test.slow";
        const MAX_TURN: Option<Duration> = Some(Duration::from_secs(35 * 60));
        type Request = Nothing;

        fn spec(&self, name: &str, _: &Nothing) -> Result<ContainerSpec, String> {
            Ok(ContainerSpec::new(name, "alpine:3"))
        }
    }

    #[test]
    fn the_actors_turn_limit_is_the_jobs() {
        assert_eq!(<ContainerActor<Slow> as Actor>::MAX_TURN, Some(Duration::from_secs(35 * 60)));
        assert_eq!(<ContainerActor<Plain> as Actor>::MAX_TURN, Some(Duration::from_secs(60 * 60)), "a pull fits");
    }

    #[test]
    fn the_prefix_must_be_a_name() {
        for prefix in ["app-", "a", "9.x_y-"] {
            assert!(ContainerSettings::new(prefix).is_ok(), "{prefix}");
        }
        for prefix in ["", "-app", ".app", "_app", "app/", "app ", "äpp"] {
            let refused = ContainerSettings::new(prefix);
            assert!(refused.is_err_and(|e| e.to_string().contains("must start with")), "{prefix}");
        }
    }

    #[test]
    fn the_defaults_are_the_designs() {
        let settings = ContainerSettings::new("app-").unwrap();
        let second = Duration::from_secs(1);
        assert_eq!((settings.poll_interval, settings.max_backoff, settings.max_errors), (2 * second, 60 * second, 10));
        assert_eq!((settings.timeout, settings.stop_grace), (None, 10 * second));
        assert_eq!((settings.log_lines, settings.log_bytes), (200, 16 * 1024));
        assert_eq!(settings.output_retention, None, "kept until the host deletes them");
        assert!(settings.remove_on_end);
    }

    #[test]
    fn the_name_is_the_prefix_and_the_key_as_given() {
        let settings = ContainerSettings::new("app-").unwrap();
        assert_eq!(settings.name("j1").unwrap(), "app-j1");
        assert_eq!(settings.name("a.b_c-9").unwrap(), "app-a.b_c-9");
        for key in ["a/b", "a b", "a@b", "é", "a%2Fb"] {
            let refused = settings.name(key);
            assert!(refused.as_ref().is_err_and(|e| e.contains(&format!("{key:?}"))), "{key}: {refused:?}");
        }
        assert!(settings.name(&"k".repeat(MAX_NAME_LENGTH - 4)).is_ok(), "200 characters");
        assert!(settings.name(&"k".repeat(MAX_NAME_LENGTH - 3)).is_err(), "201 characters");
    }

    #[test]
    fn the_backoff_doubles_up_to_its_maximum() {
        let mut settings = ContainerSettings::new("app-").unwrap();
        settings.poll_interval = Duration::from_secs(2);
        settings.max_backoff = Duration::from_secs(60);
        let waits: Vec<u64> = (1..=6).map(|errors| settings.backoff(errors).as_secs()).collect();
        assert_eq!(waits, [4, 8, 16, 32, 60, 60]);
        assert_eq!(settings.backoff(40), settings.max_backoff, "no overflow");
        assert_eq!(settings.backoff(u32::MAX), settings.max_backoff);
    }

    fn inputs(dirs: &[&str], files: &[&str]) -> Inputs {
        Inputs {
            dirs: dirs.iter().map(|path| CopyDir::new(*path)).collect(),
            files: files.iter().map(|path| CopyFile::new(*path, "x")).collect(),
            secret_files: Vec::new(),
            stored: Vec::new(),
        }
    }

    #[test]
    fn a_secret_file_needs_an_absolute_path() {
        let mut secret = inputs(&[], &[]);
        secret.secret_files.push(CopyFile::new("/run/secrets/key", "x"));
        assert_eq!(check_inputs("app-j1", &secret), Ok(()));
        secret.secret_files.push(CopyFile::new("run/secrets/key", "x"));
        let refused = check_inputs("app-j1", &secret).unwrap_err();
        assert!(refused.starts_with("invalid spec: start app-j1: relative path"), "{refused}");
    }

    #[test]
    fn a_file_at_or_above_a_folder_is_refused() {
        for (dirs, file) in [(["/out"], "/out"), (["/a/b"], "/a"), (["/out/."], "/out"), (["/a/b/c"], "/a//./b/")] {
            let refused = check_inputs("app-j1", &inputs(&dirs, &[file])).unwrap_err();
            assert!(refused.contains(&format!("the file {file} is at or above the folder {}", dirs[0])), "{refused}");
        }
    }

    #[test]
    fn folders_and_files_side_by_side_pass() {
        let side = inputs(&["/out", "/in/cache", "/a/b"], &["/in/config.json", "/out/x", "/output", "/a/bc", "/a/b/c"]);
        assert_eq!(check_inputs("app-j1", &side), Ok(()));
        assert_eq!(check_inputs("app-j1", &Inputs::default()), Ok(()));
    }

    #[test]
    fn a_path_the_rule_refuses_is_refused_with_the_runtimes_reason() {
        let refused = check_inputs("app-j1", &inputs(&["out"], &[])).unwrap_err();
        assert_eq!(refused, "invalid spec: make folders in app-j1: relative path out");
        let refused = check_inputs("app-j1", &inputs(&[], &["/in/../etc/passwd"])).unwrap_err();
        assert_eq!(refused, "invalid spec: copy into app-j1: a `..` part in /in/../etc/passwd");
        let refused = check_inputs("app-j1", &inputs(&["/out"], &["/"])).unwrap_err();
        assert_eq!(refused, "invalid spec: copy into app-j1: no file name in /");
    }

    #[test]
    fn a_stored_files_target_follows_the_files_rules() {
        let mut stored = inputs(&["/in/cache"], &[]);
        stored.stored.push(StoredCopy::new("app-src", "/out/a", "/in/../etc/passwd", 1));
        let refused = check_inputs("app-j1", &stored).unwrap_err();
        assert_eq!(refused, "invalid spec: copy into app-j1: a `..` part in /in/../etc/passwd");
        stored.stored[0].to = "/in".into();
        let refused = check_inputs("app-j1", &stored).unwrap_err();
        assert!(refused.contains("the file /in is at or above the folder /in/cache"), "{refused}");
        stored.stored[0].to = "/in/a".into();
        assert_eq!(check_inputs("app-j1", &stored), Ok(()));
    }
}
