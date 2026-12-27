//! The [`ContainerRuntime`] trait and what it reports.

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;

use crate::logs::{Tail, check_max_lines};
use crate::store_log::LogCap;
use crate::{
    ContainerError, ContainerSpec, CopyDir, CopyFile, CopyLimits, CopyOut, ErrorKind, FollowedLine, LOG_PAGE_MAX,
    Label, LogCursor, LogFollow, LogPage, NetworkSpec, VolumeSpec,
};

/// The reason of [`ContainerStatus::Failed`] for a container the runtime killed for lack of memory, exactly; the
/// container actor reports such an end with the kind [`OutOfMemory`](crate::FailureKind::OutOfMemory).
pub const OUT_OF_MEMORY: &str = "out of memory";

/// The reason of [`ContainerStatus::Failed`] for a container that ended because its
/// [`secret_files`](ContainerSpec::secret_files) never arrived, exactly: its command did not run. The container actor
/// starts such a container again, so a runtime gives this reason only when it is certain, and tells any doubt as the
/// container's own end.
pub const SECRET_FILES_LOST: &str = "the secret files did not arrive";

/// A container runtime: Docker, or the fake in tests. Use it as `Arc<dyn ContainerRuntime>` to pick one at run time.
///
/// Every call is safe to repeat: called again with the same arguments, it gives the same end state. Containers,
/// networks and volumes are found by name. Every method fails only with a [`ContainerError`], whose kind says whether
/// a retry can help. [`inspect`](Self::inspect) reports a container killed for lack of memory as
/// [`ContainerStatus::Failed`] with the reason [`OUT_OF_MEMORY`], which the container actor matches exactly: another
/// runtime must use it too. A runtime that can tell that a container's secret files never arrived says so with
/// [`SECRET_FILES_LOST`]; one that cannot reports the end as it is, and the container is not started again.
#[async_trait]
pub trait ContainerRuntime: Send + Sync + 'static {
    /// Creates the container `spec.name`, pulling its image when the backend has to, as its
    /// [`pull`](ContainerSpec::pull) policy says. An existing container of that name is kept as it is, without
    /// comparing it to `spec` and without a pull, and the call is `Ok`: the name is its identity. One thing is compared:
    /// a `spec` with the [`PREFIX_LABEL`](crate::PREFIX_LABEL), which the container actor sets, fails with `Conflict`
    /// when that container carries another value of it or none, also one made while this call pulled. One is not kept:
    /// a container whose secret files never arrived ([`SECRET_FILES_LOST`]) is removed and made again from `spec`, also
    /// from one without [`secret_files`](ContainerSpec::secret_files), as its command never ran. Fails with
    /// `InvalidSpec` first, before anything is looked up or made, for a sysctl that
    /// [`sysctls`](ContainerSpec::sysctls) does not allow or a ulimit that [`ulimits`](ContainerSpec::ulimits) does not
    /// allow.
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError>;

    /// Writes `files` into the container `name`, which must be `Created`: meant for a container before
    /// [`start`](Self::start). Repeating it writes the same files again. Fails with `Conflict` for a container that is
    /// missing, running or ended. Fails with `InvalidSpec`, before any write, for a path that is relative, has a `..`
    /// part or names no file once empty and `.` parts are dropped (`/`); one equal to a mount target, as a file cannot
    /// replace a mount point; one at or below a tmpfs with no deeper volume or bind mount, as the tmpfs mounted at
    /// start would hide it; one on a read-only mount; and, with [`read_only_root`](ContainerSpec::read_only_root), one
    /// on no volume or bind mount. `/work/./a` and `/work/a` are one file.
    async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError>;

    /// Makes the missing folders of `dirs` in the container `name`, which must be `Created`, so that a program that
    /// does not run as root can write there: each missing named folder with its [`mode`](CopyDir::mode), and each
    /// missing parent with `0o755`. For a host that prepares output folders before [`start`](Self::start).
    ///
    /// **Only what is missing is made.** An existing folder is left exactly as it is, whoever owns it and whatever its
    /// mode, also when `dirs` names it with another mode; so is an existing parent. A folder named in `dirs` gets its
    /// own mode also when it is a parent of another named folder, in any order. The same path named twice with one
    /// mode is made once. A repeat makes nothing, as everything exists then: the same end state.
    ///
    /// **Links are followed to a folder.** A symbolic link at a named path or a parent, such as `/var/run -> /run`,
    /// counts as the folder it points to; a folder made below it is made at the link's target, and the link stays.
    /// The path rule below applies to that target too. The walk of one named folder follows at most 8 links, counting
    /// every link on its way; one more is `Conflict`. Docker resolves a chain of links itself, so a chain counts as one
    /// link there, and a link loop fails with `Other` from Docker.
    ///
    /// Fails, before any write, with `Conflict` for a file or a link to anything but a folder (a missing target too)
    /// at a named path or a parent, more than 8 links in the walk, and a container that is missing, running or ended.
    /// Fails with `InvalidSpec` for a mode above `0o7777`, one path named twice with two modes, and every path
    /// [`copy_in`](Self::copy_in) refuses: relative, with a `..` part, `/`, a mount target, at or below a tmpfs, on a
    /// read-only mount, and with [`read_only_root`](ContainerSpec::read_only_root) on no volume or bind mount.
    ///
    /// Limits: the mode of a volume's own root folder cannot be set, as the path rule refuses a mount target: make a
    /// folder inside the volume, or set the mode in the image. A folder that another API caller makes between the
    /// check and the write is not seen; the container has no process yet, so nothing else can race.
    ///
    /// The default fails with `Unsupported`, so a runtime written before this method compiles unchanged; the fake and
    /// the Docker backend implement it.
    async fn make_dirs(&self, name: &str, dirs: &[CopyDir]) -> Result<(), ContainerError> {
        let _ = dirs;
        Err(ContainerError::new(
            ErrorKind::Unsupported,
            format!("make folders in {name}: make_dirs is not supported by this runtime"),
        ))
    }

    /// Starts the created container `name`. For a running, exited or failed one it is `Ok` and does nothing, so a
    /// container runs at most once. Fails with `Conflict` for a missing one.
    async fn start(&self, name: &str) -> Result<(), ContainerError>;

    /// Starts the created container `name` and gives it `files` before its command runs: for a container made with
    /// [`secret_files`](ContainerSpec::secret_files), which gets small secrets, such as a token, on a tmpfs. The files
    /// never land on the runtime's disk, are owned by the container's user, have their [`mode`](CopyFile::mode), and
    /// are gone with the container. [`copy_in`](Self::copy_in) cannot do this: it writes only before start, below the
    /// tmpfs that start mounts over it. For a container made with `secret_files`, [`start`](Self::start) is this call
    /// with no files: its command runs without any.
    ///
    /// **The state first.** For a running, exited or failed container it is `Ok` and gives no files, without checking
    /// them, as for `start`: a container runs at most once. Fails with `Conflict` for a missing one.
    ///
    /// **Checked before start.** Fails with `InvalidSpec`, nothing started, when the container was made without
    /// `secret_files` and `files` is not empty, or when a file breaks a rule: the path rule of `copy_in` (absolute,
    /// no `..` part, not `/`); no control character and no trailing space in its path; its folder is the target of a
    /// tmpfs of the container, with no volume or bind mount at or below that target; a mode of at most `0o777`; at
    /// most 16 files, each at most 64 KiB, with distinct paths. No message names a file's contents.
    ///
    /// The default calls `start` when `files` is empty and fails with `Unsupported` otherwise, so a runtime written
    /// before this method compiles unchanged; the fake and the Docker backend implement it.
    async fn start_with_files(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        if files.is_empty() {
            return self.start(name).await;
        }
        Err(ContainerError::new(
            ErrorKind::Unsupported,
            format!("start {name}: start_with_files is not supported by this runtime"),
        ))
    }

    /// The status of the container `name`; [`ContainerStatus::Missing`] when there is none, not an error.
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError>;

    /// Whether the container `name` carries `label`; `None` when there is no container of that name. The container actor
    /// asks this before it adopts, starts, reads, stops or removes a container, so that it leaves another job's alone;
    /// once per poll of a running container whose job asked for progress.
    ///
    /// The default looks for the name in [`list`](Self::list) and, when it is not there, asks
    /// [`inspect`](Self::inspect), so a runtime written before this method compiles unchanged; implement it where
    /// listing is slow or can leave a container out. The Docker backend inspects the one container.
    async fn has_label(&self, name: &str, label: &Label) -> Result<Option<bool>, ContainerError> {
        if self.list(label).await?.iter().any(|container| container.name == name) {
            return Ok(Some(true));
        }
        Ok((self.inspect(name).await? != ContainerStatus::Missing).then_some(false))
    }

    /// The last `tail_lines` lines of the container's stdout and stderr together, as lossy UTF-8. Fails with
    /// `Conflict` for a missing container, and with `Unsupported` for one whose log the runtime can never read, such
    /// as Docker's log driver `none`.
    async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError>;

    /// Up to `max_lines` log lines of the container `name` after `cursor` (from the first line for `None`), each
    /// with its time, its stream and its text as lossy UTF-8 without the newline, and the cursor to call again with.
    /// For a host that follows a run's output and keeps it outside the container, such as the container actor with a
    /// store ([`ContainerActor::with_store`](crate::ContainerActor::with_store)). A page goes to a store, not into
    /// actor state; called in a turn, a long read needs the job's [`MAX_TURN`](crate::ContainerJob::MAX_TURN).
    ///
    /// Paging to the end gives every line once, in log order, and the same cursor gives the same lines first. The order
    /// within each stream holds; between stdout and stderr it is Docker's, which can store a stderr line before stdout
    /// lines written just before it. A page with fewer than `max_lines` lines has read everything there is now: call
    /// again later with [`next`](LogPage::next), which an empty page leaves at the cursor given (the start for `None`).
    /// `max_lines` outside 1 to [`LOG_PAGE_MAX`](crate::LOG_PAGE_MAX) fails with `InvalidSpec` before any read. A
    /// missing container fails with `Conflict`, also when it is removed during the read; a created one gives an empty
    /// page, a running or ended one its lines. A container whose log the runtime can never read, such as Docker's log
    /// driver `none`, fails with `Unsupported`, so a follower stops; it may retry the other kinds, counting errors in a
    /// row.
    ///
    /// Limits, from how Docker keeps logs: a line stamped before the cursor's second but written after it (a race of
    /// microseconds at a second boundary between stdout and stderr) is missed. Each read makes Docker scan the log
    /// from the cursor's second, so poll gently, every few seconds, not in a tight loop. Log rotation that removes
    /// part of that second shifts the cursor's count. A line longer than 16 KiB comes back as several lines, as
    /// Docker stores it in parts. Docker takes the second as a 32-bit number: a cursor after January 2038 fails with
    /// `Other` rather than read from the wrong time.
    ///
    /// The default fails with `Unsupported`, so a runtime written before this method compiles unchanged; the fake and
    /// the Docker backend implement it.
    async fn logs_since(
        &self,
        name: &str,
        cursor: Option<LogCursor>,
        max_lines: u32,
    ) -> Result<LogPage, ContainerError> {
        let _ = (cursor, max_lines);
        Err(ContainerError::new(
            ErrorKind::Unsupported,
            format!("logs of {name}: logs_since is not supported by this runtime"),
        ))
    }

    /// The last `max_lines` log lines of the container `name`, oldest first, each with its time, its stream and
    /// [`next`](crate::FollowedLine::next), the cursor to read on from after it with [`logs_since`](Self::logs_since)
    /// or [`follow_logs`](Self::follow_logs). For a reader that wants the end of a long log and then what comes after
    /// it, such as `cicada logs --tail 10 -f`; [`logs`](Self::logs) gives plain text without a cursor. No lines when
    /// the log is empty. The errors, the bounds of `max_lines` and the limits are those of `logs_since`.
    ///
    /// The default reads the log from its first line with `logs_since`, 1000 lines at a time, and stops after 100,000:
    /// of a longer log it gives the last lines of those. So a runtime written before this method compiles unchanged;
    /// implement it where the runtime can read a log from its end. The fake and the Docker backend do.
    async fn logs_tail(&self, name: &str, max_lines: u32) -> Result<Vec<FollowedLine>, ContainerError> {
        check_max_lines(name, max_lines)?;
        let mut tail = Tail::new(None, max_lines);
        let (mut cursor, mut read) = (None, 0);
        while read < LogCap::DEFAULT.lines {
            let page = self.logs_since(name, cursor, LOG_PAGE_MAX).await?;
            let lines = page.lines.len();
            page.lines.into_iter().for_each(|line| tail.push(line));
            (cursor, read) = (Some(page.next), read + lines as u64);
            if lines < LOG_PAGE_MAX as usize {
                break;
            }
        }
        Ok(tail.finish())
    }

    /// Follows the log of the container `name` after `cursor` (from the first line for `None`): a stream of the lines
    /// there are now, then of each line as it is written, each with its time, its stream, its text as lossy UTF-8
    /// without the newline, and [`next`](crate::FollowedLine::next), the cursor [`logs_since`](Self::logs_since) would give
    /// after it. For a follower outside a turn that shows a run's output within a second, such as a live view; a
    /// follower that pages a store keeps polling `logs_since`. Never read it in a turn: it waits as long as the
    /// container runs.
    ///
    /// **A cursor to go on from.** Keep the `next` of the last line kept: a follow, or a `logs_since`, from it goes on
    /// with the next line, without a gap or a repeat.
    ///
    /// **Order.** The order within each stream holds; between stdout and stderr it is Docker's, which can store a
    /// stderr line before stdout lines written just before it.
    ///
    /// **The end.** The stream ends by itself after the last line of a container that ended, also when the container is
    /// removed during the follow (Docker kills it first, which closes its log), and at once, without lines, for a
    /// created one. An end looks the same in each case: call [`inspect`](Self::inspect) after it to learn whether the
    /// container still runs, and so whether to call again from the last `next`. After its end, a follow keeps
    /// ending: a read after it gives the end again, on every runtime. Dropping the stream closes the read.
    ///
    /// **Errors.** A missing container fails the call with `Conflict`. A container whose log the runtime can never
    /// read, such as Docker's log driver `none`, gives `Unsupported` as the first item, so a follower stops. A read
    /// error is the last item: call again from the last `next`, counting errors in a row.
    ///
    /// Limits, as for `logs_since`: a line stamped before the cursor's second but written after it is missed; log
    /// rotation that removes part of that second shifts the cursor's count; a line longer than 16 KiB comes as several
    /// lines, as Docker stores it in parts; a cursor after January 2038 fails the call with `Other` on Docker.
    ///
    /// The default fails with `Unsupported`, so a runtime written before this method compiles unchanged; the fake and
    /// the Docker backend implement it.
    async fn follow_logs(&self, name: &str, cursor: Option<LogCursor>) -> Result<LogFollow, ContainerError> {
        let _ = cursor;
        Err(ContainerError::new(
            ErrorKind::Unsupported,
            format!("follow the logs of {name}: follow_logs is not supported by this runtime"),
        ))
    }

    /// The regular files at or below `path` of the container `name`, created, running or ended (until
    /// [`remove`](Self::remove)): every file below a folder, or the one file `path` names. Each kept file is whole,
    /// with its absolute path, contents and permission bits, so it can go to [`copy_in`](Self::copy_in) of another
    /// container. For a host that collects a run's artifacts after it ended, as the container actor with a store does,
    /// or reads a small progress file while it runs. The files go to a store, not into actor state; called in a turn,
    /// a long copy needs the job's [`MAX_TURN`](crate::ContainerJob::MAX_TURN).
    ///
    /// **Limits.** A file goes into [`files`](CopyOut::files) when its size fits what is left of
    /// [`max_bytes`](CopyLimits::max_bytes); else it is in [`skipped`](CopyOut::skipped) with its size, and the copy
    /// goes on. A file is whole or skipped, never cut. Once `files` and `skipped` together hold
    /// [`max_files`](CopyLimits::max_files) entries, the next entry that would go into either stops the copy, and one
    /// last skipped entry for `path` says the rest was not read; with exactly `max_files` entries there is no such
    /// entry. The regular files read, kept and skipped alike, and 512 bytes for each folder below `path` add up to at
    /// most [`max_read`](CopyLimits::max_read) bytes: a file or folder that would take them past it stops the copy the
    /// same way, with one last entry for `path` that says so, so a huge file ends the copy where its data starts. So
    /// memory is at most `max_bytes`, plus `max_files + 1` paths, and the copy reads at most `max_read` bytes, whatever
    /// the folder holds.
    ///
    /// **Links.** Only regular files are copied, and no link is followed: a symbolic link, inside the folder or out
    /// of it, a hard link, a device, a pipe and a socket are skipped with a reason, and so is an entry whose name is
    /// not under `path`. A folder is not listed: the paths of its files show it.
    ///
    /// Fails with `InvalidSpec`, before any call, for a `path` that is relative, has a `..` part or names no file once
    /// empty and `.` parts are dropped (`/`), and for a zero limit. Files come back under the cleaned path. Fails with
    /// `Conflict` for a missing container, also one removed during the call. A missing `path` gives an empty result.
    ///
    /// **What the container shows.** Files written to a tmpfs are gone once the container ended (Docker then shows
    /// the image's files under that path, if any): artifacts belong on the container's own file system or on a
    /// volume. A file being written while it is read can come back half written: a program that updates a progress
    /// file should write it to a temporary name in the same folder and rename it into place.
    ///
    /// Further limits: dropping the returned future does not stop the read, which goes on to the end of what the
    /// runtime sends and then drops it. A file that grows, shrinks or vanishes while Docker builds its archive can
    /// come back short, or be missing, without an error. The order of the entries, and so which files fit the limits
    /// first, may differ between Docker engine versions.
    ///
    /// The default fails with `Unsupported`, so a runtime written before this method compiles unchanged; the fake and
    /// the Docker backend implement it.
    async fn copy_out(&self, name: &str, path: &str, limits: CopyLimits) -> Result<CopyOut, ContainerError> {
        let _ = (path, limits);
        Err(ContainerError::new(
            ErrorKind::Unsupported,
            format!("copy out of {name}: copy_out is not supported by this runtime"),
        ))
    }

    /// Stops the running container `name`, killing it after `grace`; it then reports `Exited` with the code the
    /// runtime gave the stopped process (Docker: 143 after SIGTERM, 137 after the grace period). A created container
    /// stays `Created`, an ended one keeps its end, and a missing one is `Ok`.
    async fn stop(&self, name: &str, grace: Duration) -> Result<(), ContainerError>;

    /// Removes the container `name`, forced: a running one is killed first. A missing one is `Ok`.
    async fn remove(&self, name: &str) -> Result<(), ContainerError>;

    /// The containers that carry `label`, with their status and their [`id`](ContainerSummary::id), in name order.
    async fn list(&self, label: &Label) -> Result<Vec<ContainerSummary>, ContainerError>;

    /// Creates the network `spec.name`, or finds it. If its `internal` or `isolated` flag differs, fails with
    /// `Conflict`. An `isolated` spec requires `internal`, else the call fails with `InvalidSpec`. An implementation
    /// must honour `isolated` or fail with `Unsupported`.
    async fn ensure_network(&self, spec: &NetworkSpec) -> Result<(), ContainerError>;

    /// Removes the network named exactly `name` when no running container uses it, and answers
    /// [`Removed`](NetworkRemoval::Removed); answers [`InUse`](NetworkRemoval::InUse), and keeps it, while a running
    /// container is attached, and [`Absent`](NetworkRemoval::Absent) when there is none. A network whose containers
    /// are only created or exited is removed, as Docker does. For a host that made a network for some containers and
    /// removes it after the last of them, such as the container actor for its job's
    /// [`networks`](crate::ContainerJob::networks).
    ///
    /// It never removes a network of another name: Docker's delete also takes an id or a prefix of one, so the Docker
    /// backend inspects the name first and deletes the id it found under it. Docker answers 403 for a network with
    /// active endpoints, and 409 on some versions; both are `InUse`.
    ///
    /// Required, with no default: one that removes nothing would leave a network behind for every container job that
    /// has one, so a host's own runtime implements it.
    async fn remove_network(&self, name: &str) -> Result<NetworkRemoval, ContainerError>;

    /// The network named exactly `name`, with its `internal` and `isolated` flags and its labels; `None` when there is
    /// none, not an error. It creates and changes nothing, so a host can check a network name from a caller, such as
    /// that it is an internal, isolated network of its own work, before trusting it: unlike
    /// [`ensure_network`](Self::ensure_network), a stale or mistyped name leaves no network behind.
    ///
    /// Fails with `DaemonUnavailable` when the runtime cannot be reached, and otherwise with the kind its backend maps
    /// the failure to (on Docker, `InvalidSpec` for a name that matches more than one network, else mostly `Other`).
    /// Every failure is an error, never `None`, so a check that needs a network fails closed.
    ///
    /// Docker's inspect also matches a network's id or a prefix of it: the Docker backend reports a network whose name
    /// differs as `None`. It reads `isolated` as `false` from a daemon below API 1.48 (Docker 28), which keeps the
    /// isolated gateway modes in a network's options without implementing them.
    ///
    /// The default fails with `Unsupported`, so a runtime written before this method compiles unchanged; the fake and
    /// the Docker backend implement it.
    async fn inspect_network(&self, name: &str) -> Result<Option<NetworkInfo>, ContainerError> {
        Err(ContainerError::new(
            ErrorKind::Unsupported,
            format!("inspect network {name}: inspect_network is not supported by this runtime"),
        ))
    }

    /// Creates the volume `spec.name`, or finds it.
    async fn ensure_volume(&self, spec: &VolumeSpec) -> Result<(), ContainerError>;

    /// Removes every container, then every network, then every volume that carries `label`, and says what it removed
    /// and what it skipped. Best effort: a network or volume still in use, or anything the runtime refuses to remove,
    /// is skipped with its reason and the sweep goes on; only `DaemonUnavailable` ends it with an error, and the next
    /// sweep finishes the work. `Ok` with nothing removed when nothing carries the label. The result names only what
    /// this sweep removed or skipped: something already gone, or a container another caller is removing, is in no list.
    async fn sweep(&self, label: &Label) -> Result<Swept, ContainerError>;

    /// The processor kind and operating system of the runtime, which also shows that it answers. It changes nothing
    /// and is safe to repeat. A runtime that cannot be reached fails with `DaemonUnavailable`.
    ///
    /// Docker answers with the fields `Arch` and `Os` of its `GET /version`, as they are: Go's names, the spelling of
    /// image platforms (`amd64`, `arm64`, `arm`; `linux`), so they compare with an image's platform as they are. Docker
    /// gives no variant: `arm` does not say `v6` or `v7`. A missing or empty field is `Other`.
    ///
    /// The call has no time limit of its own: Docker's client gives up after 120 seconds. A host that wants a faster
    /// answer wraps the call in `tokio::time::timeout`. A Docker that answers but is not healthy fails with `Other`,
    /// as for every call: a 5xx, such as a Docker Desktop engine that is starting, and a Docker below the API floor
    /// (Docker 25). So a liveness check treats every error but `Unsupported` as "not here this round".
    ///
    /// The Docker backend also reads Docker's `/info` for the daemon's [`id`](RuntimeInfo::id), a second call next to
    /// `/version`; an error of either fails the call. `/info` gathers the daemon's whole state and can take seconds on
    /// a busy daemon, so a host that probes often pays it at every probe.
    ///
    /// The default fails with `Unsupported`, so a runtime written before this method compiles unchanged; the fake and
    /// the Docker backend implement it.
    async fn info(&self) -> Result<RuntimeInfo, ContainerError> {
        Err(ContainerError::new(ErrorKind::Unsupported, "runtime info: info is not supported by this runtime"))
    }
}

/// What [`info`](ContainerRuntime::info) reports: the runtime's processor kind and operating system, in the spelling
/// of image platforms, and the id of the runtime instance when it has one.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeInfo {
    /// The processor kind, such as `amd64` or `arm64`; no variant.
    pub arch: String,
    /// The operating system, such as `linux`.
    pub os: String,
    /// The id of the runtime instance: for Docker the daemon's `ID` of `/info`, the same for every node that talks to
    /// that daemon, so a placement offer can name it as its resource key (ADR 0072). `None` when the runtime gives
    /// none or an empty one. Docker does not promise the format of the id, only that it names the daemon.
    pub id: Option<String>,
}

impl RuntimeInfo {
    /// A runtime on the processor kind `arch` and the operating system `os`, without an id.
    pub fn new(arch: impl Into<String>, os: impl Into<String>) -> Self {
        Self { arch: arch.into(), os: os.into(), id: None }
    }

    /// The same info with the runtime instance's id `id`.
    pub fn with_id(self, id: impl Into<String>) -> Self {
        Self { id: Some(id.into()), ..self }
    }
}

/// A network as [`inspect_network`](ContainerRuntime::inspect_network) reads it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkInfo {
    /// The network's name.
    pub name: String,
    /// Whether its containers have no route outside the network.
    pub internal: bool,
    /// Whether the bridge has no host address, so its containers cannot reach the host through it.
    pub isolated: bool,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
}

impl NetworkInfo {
    /// The network `name` with `internal` and `isolated` both false and no labels.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), internal: false, isolated: false, labels: BTreeMap::new() }
    }
}

/// What [`remove_network`](ContainerRuntime::remove_network) did.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkRemoval {
    /// The network was there and is removed.
    Removed,
    /// There is no network of that name.
    Absent,
    /// A running container uses the network, which stays.
    InUse,
}

/// The status of a container. Two end states tell a program's own exit from the runtime's failure.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContainerStatus {
    /// There is no container of that name.
    Missing,
    /// Created and not started.
    Created,
    /// Its process runs.
    Running,
    /// Its process exited with `code`; a container ended by [`stop`](ContainerRuntime::stop) is here too.
    Exited {
        /// The exit code.
        code: i64,
    },
    /// The runtime ended it: it did not start, ran out of memory or was lost by the runtime.
    Failed {
        /// The exit code, when the runtime has one.
        code: Option<i64>,
        /// Why: exactly [`OUT_OF_MEMORY`] for a container killed for lack of memory, and exactly
        /// [`SECRET_FILES_LOST`] for one whose secret files never arrived.
        reason: String,
    },
}

impl ContainerStatus {
    /// Whether the container ended before its command ran, as its secret files never arrived.
    pub(crate) fn lost_secret_files(&self) -> bool {
        matches!(self, Self::Failed { reason, .. } if reason == SECRET_FILES_LOST)
    }
}

/// A container found by [`list`](ContainerRuntime::list).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerSummary {
    /// Its name.
    pub name: String,
    /// Its status.
    pub status: ContainerStatus,
    /// What tells it from an earlier or a later container of the same name, such as Docker's container id. `None` from
    /// a runtime that does not say: then a [`LogArchiver`](crate::LogArchiver) takes a container that is made again
    /// under its name between two rounds for the old one, and does not read it again when it was done with that one.
    pub id: Option<String>,
}

impl ContainerSummary {
    /// The container `name` with `status`, without an [`id`](Self::id): a runtime sets that field after.
    pub fn new(name: impl Into<String>, status: ContainerStatus) -> Self {
        Self { name: name.into(), status, id: None }
    }
}

/// What a [`sweep`](ContainerRuntime::sweep) removed, per kind, and what it skipped. Something another caller removed
/// first, or a container another caller is removing, is in no list.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// The names of the containers this sweep removed.
    pub containers: Vec<String>,
    /// The names of the networks this sweep removed.
    pub networks: Vec<String>,
    /// The names of the volumes this sweep removed.
    pub volumes: Vec<String>,
    /// What it left, with the reason.
    pub skipped: Vec<Skipped>,
}

/// Something a [`sweep`](ContainerRuntime::sweep) left in place.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    /// Its kind.
    pub resource: Resource,
    /// Its name.
    pub name: String,
    /// Why it is left, such as the container that still uses a network.
    pub reason: String,
}

impl Skipped {
    /// The `resource` called `name`, left for `reason`.
    pub fn new(resource: Resource, name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self { resource, name: name.into(), reason: reason.into() }
    }
}

/// A kind of thing the runtime keeps.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    /// A container.
    Container,
    /// A network.
    Network,
    /// A volume.
    Volume,
}
