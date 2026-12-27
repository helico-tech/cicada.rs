//! [`FakeRuntime`]: an in-memory [`ContainerRuntime`] for tests (feature `testing`).

use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;
use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use async_trait::async_trait;
use futures_core::Stream;

use crate::copy::{Collector, EntryKind};
use crate::dirs::{Stat, ToMake, named, walk};
use crate::logs::{Counter, Tail, check_max_lines, page};
use crate::paths::{MountTarget, Mounted, deepest_mount, path_parts, place, secret_paths};
use crate::{
    ContainerError, ContainerRuntime, ContainerSpec, ContainerStatus, ContainerSummary, CopyDir, CopyFile, CopyLimits,
    CopyOut, ErrorKind, FollowedLine, Label, LogCursor, LogFollow, LogLine, LogPage, LogStream, MountKind, NetworkInfo,
    NetworkRemoval, NetworkSpec, Networking, PREFIX_LABEL, Resource, RuntimeInfo, Skipped, Swept, VolumeSpec,
};

/// The exit code of a container the fake stops, as Docker reports one ended by SIGTERM.
const STOPPED_CODE: i64 = 143;

/// An in-memory [`ContainerRuntime`] that follows the trait's repeat rules. Clones share their state.
///
/// It keeps containers, networks and volumes by name with their labels and states, and answers at once: it uses no
/// timer, so it runs under paused time. A test scripts it: [`exit_with`](Self::exit_with) ends a running container,
/// [`set_logs`](Self::set_logs) and [`push_log`](Self::push_log) give it output, which
/// [`follow_logs`](ContainerRuntime::follow_logs) streams and [`fail_follows`](Self::fail_follows) breaks,
/// [`put_file`](Self::put_file) gives
/// it a file to copy out, [`make_dirs`](ContainerRuntime::make_dirs) keeps the folders it makes with their modes,
/// [`start_with_files`](ContainerRuntime::start_with_files) keeps the secret files it gives, which
/// [`secret_files`](Self::secret_files) reads back,
/// [`set_info`](Self::set_info) sets what [`info`](ContainerRuntime::info) answers (`amd64` on `linux` until then),
/// [`fail_next`](Self::fail_next) and [`fail_always`](Self::fail_always) make calls of a
/// method fail without effect, and [`calls`](Self::calls) lists every call in order. It models no images, so a
/// [`pull`](ContainerSpec::pull) policy changes nothing; it checks [`sysctls`](ContainerSpec::sysctls) and
/// [`ulimits`](ContainerSpec::ulimits) as Docker does and keeps them with the spec, running no process they could
/// limit; it checks the form of a [`runtime`](ContainerSpec::runtime) and keeps it with the spec, knowing every
/// well-formed name. A started
/// container runs until a test ends it or [`stop`](ContainerRuntime::stop) does (exit code 143).
/// [`remove_network`](ContainerRuntime::remove_network) counts a network in use while a running container is attached
/// to it, as Docker does.
#[derive(Clone, Debug, Default)]
pub struct FakeRuntime {
    state: Arc<Mutex<State>>,
}

#[derive(Debug, Default)]
struct State {
    containers: BTreeMap<String, FakeContainer>,
    networks: BTreeMap<String, NetworkSpec>,
    volumes: BTreeMap<String, VolumeSpec>,
    calls: Vec<Call>,
    fail_next: Vec<(Method, ErrorKind)>,
    fail_always: Vec<(Method, ErrorKind)>,
    /// What `info` answers; `amd64` on `linux` for `None`.
    info: Option<RuntimeInfo>,
    /// The open follows of `follow_logs`, by id, until their stream is dropped.
    follows: BTreeMap<u64, OpenFollow>,
    /// The id of the next follow.
    next_follow: u64,
    /// How many containers were made, for their ids.
    made: u64,
}

/// An open follow: the lines it has still to give, and how it ends.
#[derive(Debug)]
struct OpenFollow {
    /// The container it follows.
    name: String,
    /// The lines not given yet, the ones before the cursor too: the stream's counter drops those.
    pending: VecDeque<LogLine>,
    /// Whether the log ends after `pending`: the container ended or was removed, or was created at the call.
    ended: bool,
    /// The error of `fail_follows`, given in place of the pending lines and then the end.
    error: Option<ErrorKind>,
    /// The task that waits for a line or the end.
    waker: Option<Waker>,
}

impl OpenFollow {
    fn wake(&mut self) {
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
    }
}

impl State {
    /// Ends the open follows of `name` after the lines they hold: the container ended or is gone.
    fn end_follows(&mut self, name: &str) {
        for follow in self.follows.values_mut().filter(|follow| follow.name == name) {
            follow.ended = true;
            follow.wake();
        }
    }
}

/// The stream of a follow of the fake: it reads its [`OpenFollow`] and drops it when dropped.
struct FakeFollow {
    state: Arc<Mutex<State>>,
    id: u64,
    name: String,
    counter: Counter,
}

impl Stream for FakeFollow {
    type Item = Result<FollowedLine, ContainerError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        let mut state = this.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(follow) = state.follows.get_mut(&this.id) else { return Poll::Ready(None) };
        if let Some(kind) = follow.error.take() {
            follow.pending.clear();
            follow.ended = true;
            let message = format!("scripted failure of the follow of {}", this.name);
            return Poll::Ready(Some(Err(ContainerError::new(kind, message))));
        }
        while let Some(line) = follow.pending.pop_front() {
            if let Some(followed) = this.counter.follow(line) {
                return Poll::Ready(Some(Ok(followed)));
            }
        }
        if follow.ended {
            return Poll::Ready(None);
        }
        follow.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl Drop for FakeFollow {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.follows.remove(&self.id);
    }
}

#[derive(Debug)]
struct FakeContainer {
    /// Its id, which no other container of the runtime has.
    id: String,
    spec: ContainerSpec,
    status: ContainerStatus,
    /// Its log lines in log order, which `logs` and `logs_since` both read.
    logs: Vec<LogLine>,
    /// Its files by cleaned path, from `copy_in` and `put_file`.
    files: BTreeMap<String, CopyFile>,
    /// The folders `make_dirs` made, by cleaned path, with their modes.
    dirs: BTreeMap<String, u32>,
    /// The secret files `start_with_files` gave it, under their cleaned paths, in order.
    secret_files: Vec<CopyFile>,
}

impl FakeContainer {
    /// What is at the cleaned `path`: a held file; a folder when it was made, or is a parent of a held file or folder
    /// or the target or a parent of a volume or bind mount; else nothing. The fake has no links.
    fn stat(&self, path: &str) -> Stat {
        if self.files.contains_key(path) {
            return Stat::Other;
        }
        let below = format!("{path}/");
        let held = self.files.keys().chain(self.dirs.keys()).any(|held| held.starts_with(&below));
        let mounted = self.spec.mounts.iter().any(|m| {
            let target = format!("/{}", MountTarget::new(&m.target, Mounted::Tmpfs).parts.join("/"));
            target == path || target.starts_with(&below)
        });
        if self.dirs.contains_key(path) || held || mounted { Stat::Folder } else { Stat::Missing }
    }
}

/// Runs a future that never waits, such as the walk over the fake's stat, to its end at its first poll.
fn ready<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("the fake's stat never waits"),
    }
}

/// A method of [`ContainerRuntime`], to script failures of the [`FakeRuntime`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    /// [`ContainerRuntime::create`].
    Create,
    /// [`ContainerRuntime::copy_in`].
    CopyIn,
    /// [`ContainerRuntime::make_dirs`].
    MakeDirs,
    /// [`ContainerRuntime::start`].
    Start,
    /// [`ContainerRuntime::start_with_files`].
    StartWithFiles,
    /// [`ContainerRuntime::inspect`].
    Inspect,
    /// [`ContainerRuntime::logs`].
    Logs,
    /// [`ContainerRuntime::logs_since`].
    LogsSince,
    /// [`ContainerRuntime::logs_tail`].
    LogsTail,
    /// [`ContainerRuntime::follow_logs`]: its call; [`fail_follows`](FakeRuntime::fail_follows) breaks an open follow.
    FollowLogs,
    /// [`ContainerRuntime::copy_out`].
    CopyOut,
    /// [`ContainerRuntime::stop`].
    Stop,
    /// [`ContainerRuntime::remove`].
    Remove,
    /// [`ContainerRuntime::list`].
    List,
    /// [`ContainerRuntime::ensure_network`].
    EnsureNetwork,
    /// [`ContainerRuntime::inspect_network`].
    InspectNetwork,
    /// [`ContainerRuntime::remove_network`].
    RemoveNetwork,
    /// [`ContainerRuntime::ensure_volume`].
    EnsureVolume,
    /// [`ContainerRuntime::sweep`].
    Sweep,
    /// [`ContainerRuntime::info`].
    Info,
}

/// A call the [`FakeRuntime`] received, with its arguments; failed calls too.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// [`ContainerRuntime::create`] with its spec.
    Create(Box<ContainerSpec>),
    /// [`ContainerRuntime::copy_in`] with its files.
    CopyIn {
        /// The container.
        name: String,
        /// The files.
        files: Vec<CopyFile>,
    },
    /// [`ContainerRuntime::make_dirs`] with its folders.
    MakeDirs {
        /// The container.
        name: String,
        /// The folders, as given.
        dirs: Vec<CopyDir>,
    },
    /// [`ContainerRuntime::start`].
    Start(String),
    /// [`ContainerRuntime::start_with_files`] with the path and length of each file, as given, never its contents.
    StartWithFiles {
        /// The container.
        name: String,
        /// The path and the length in bytes of each file.
        files: Vec<(String, usize)>,
    },
    /// [`ContainerRuntime::inspect`].
    Inspect(String),
    /// [`ContainerRuntime::logs`].
    Logs {
        /// The container.
        name: String,
        /// The lines asked for.
        tail_lines: u32,
    },
    /// [`ContainerRuntime::logs_since`].
    LogsSince {
        /// The container.
        name: String,
        /// The cursor given.
        cursor: Option<LogCursor>,
        /// The page size asked for.
        max_lines: u32,
    },
    /// [`ContainerRuntime::logs_tail`].
    LogsTail {
        /// The container.
        name: String,
        /// The lines asked for.
        max_lines: u32,
    },
    /// [`ContainerRuntime::follow_logs`].
    FollowLogs {
        /// The container.
        name: String,
        /// The cursor given.
        cursor: Option<LogCursor>,
    },
    /// [`ContainerRuntime::copy_out`].
    CopyOut {
        /// The container.
        name: String,
        /// The path asked for, as given.
        path: String,
        /// The limits.
        limits: CopyLimits,
    },
    /// [`ContainerRuntime::stop`].
    Stop {
        /// The container.
        name: String,
        /// The grace period.
        grace: Duration,
    },
    /// [`ContainerRuntime::remove`].
    Remove(String),
    /// [`ContainerRuntime::list`].
    List(Label),
    /// [`ContainerRuntime::ensure_network`].
    EnsureNetwork(NetworkSpec),
    /// [`ContainerRuntime::inspect_network`] with the name asked for.
    InspectNetwork(String),
    /// [`ContainerRuntime::remove_network`] with the name asked for.
    RemoveNetwork(String),
    /// [`ContainerRuntime::ensure_volume`].
    EnsureVolume(VolumeSpec),
    /// [`ContainerRuntime::sweep`].
    Sweep(Label),
    /// [`ContainerRuntime::info`].
    Info,
}

impl Call {
    fn method(&self) -> Method {
        match self {
            Self::Create(_) => Method::Create,
            Self::CopyIn { .. } => Method::CopyIn,
            Self::MakeDirs { .. } => Method::MakeDirs,
            Self::Start(_) => Method::Start,
            Self::StartWithFiles { .. } => Method::StartWithFiles,
            Self::Inspect(_) => Method::Inspect,
            Self::Logs { .. } => Method::Logs,
            Self::LogsSince { .. } => Method::LogsSince,
            Self::LogsTail { .. } => Method::LogsTail,
            Self::FollowLogs { .. } => Method::FollowLogs,
            Self::CopyOut { .. } => Method::CopyOut,
            Self::Stop { .. } => Method::Stop,
            Self::Remove(_) => Method::Remove,
            Self::List(_) => Method::List,
            Self::EnsureNetwork(_) => Method::EnsureNetwork,
            Self::InspectNetwork(_) => Method::InspectNetwork,
            Self::RemoveNetwork(_) => Method::RemoveNetwork,
            Self::EnsureVolume(_) => Method::EnsureVolume,
            Self::Sweep(_) => Method::Sweep,
            Self::Info => Method::Info,
        }
    }
}

impl FakeRuntime {
    /// An empty runtime.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ends the running container `name` with `status`, `Exited` or `Failed`. `Failed` with the reason
    /// [`SECRET_FILES_LOST`](crate::SECRET_FILES_LOST) is what a container is left with whose node died between its
    /// start and the write of its secret files.
    ///
    /// # Panics
    ///
    /// When the container is not running or `status` is not an end state: the test is wrong.
    pub fn exit_with(&self, name: &str, status: ContainerStatus) {
        assert!(
            matches!(status, ContainerStatus::Exited { .. } | ContainerStatus::Failed { .. }),
            "exit_with({name:?}) needs Exited or Failed, not {status:?}"
        );
        let mut state = self.lock();
        let container = state.containers.get_mut(name).unwrap_or_else(|| panic!("exit_with: no container {name:?}"));
        assert_eq!(container.status, ContainerStatus::Running, "exit_with: container {name:?} is not running");
        container.status = status;
        state.end_follows(name);
    }

    /// Sets the output of the container `name`, which [`logs`](ContainerRuntime::logs) returns the tail of: one
    /// [`LogStream::Out`] line per line of `text`, stamped at the Unix epoch, in place of every earlier line.
    /// [`logs_since`](ContainerRuntime::logs_since) pages the same lines. An open
    /// [`follow_logs`](ContainerRuntime::follow_logs) keeps the lines it had: the new ones reach only later calls.
    ///
    /// # Panics
    ///
    /// When there is no container `name`.
    pub fn set_logs(&self, name: &str, text: impl Into<String>) {
        let epoch = cicada::time::from_micros(0);
        let lines = text.into().lines().map(|line| LogLine::new(epoch, LogStream::Out, line)).collect();
        self.change(name, "set_logs", |container| container.logs = lines);
    }

    /// Adds `line` to the end of the log of the container `name`. Times may repeat or go back, as on Docker, where
    /// stdout and stderr are stamped apart; [`logs_since`](ContainerRuntime::logs_since) pages them as Docker does,
    /// and every open [`follow_logs`](ContainerRuntime::follow_logs) of the container gives it next.
    ///
    /// # Panics
    ///
    /// When there is no container `name`.
    pub fn push_log(&self, name: &str, line: LogLine) {
        let mut state = self.lock();
        for follow in state.follows.values_mut().filter(|follow| follow.name == name && !follow.ended) {
            follow.pending.push_back(line.clone());
            follow.wake();
        }
        let container = state.containers.get_mut(name).unwrap_or_else(|| panic!("push_log: no container {name:?}"));
        container.logs.push(line);
    }

    /// Ends every open [`follow_logs`](ContainerRuntime::follow_logs) of the container `name` with an error of `kind`
    /// as its next item, in place of the lines it has not given yet, and then the end: a broken read, so a test can
    /// make a follower call again from its last cursor. A follow whose container already ended keeps its unread
    /// lines and its end, and gets no error. Later follows are not affected; with no open follow it does nothing.
    pub fn fail_follows(&self, name: &str, kind: ErrorKind) {
        let mut state = self.lock();
        for follow in state.follows.values_mut().filter(|follow| follow.name == name && !follow.ended) {
            follow.error = Some(kind);
            follow.wake();
        }
    }

    /// Adds `file` to the container `name`, in any state, as if its program wrote it there, in place of a file at the
    /// same path; `/out/./a` and `/out/a` are one file. [`copy_out`](ContainerRuntime::copy_out) reads it, unless it
    /// lies on a tmpfs and the container has ended.
    ///
    /// # Panics
    ///
    /// When there is no container `name`, or the path is relative, has a `..` part or names no file.
    pub fn put_file(&self, name: &str, file: CopyFile) {
        let parts = path_parts("put_file into", name, &file.path).unwrap_or_else(|error| panic!("{error}"));
        let file = CopyFile { path: format!("/{}", parts.join("/")), ..file };
        self.change(name, "put_file", |container| {
            container.files.insert(file.path.clone(), file);
        });
    }

    /// The secret files [`start_with_files`](ContainerRuntime::start_with_files) gave the container `name`, under their
    /// cleaned paths, in order; none when it was started without them.
    ///
    /// # Panics
    ///
    /// When there is no container `name`.
    pub fn secret_files(&self, name: &str) -> Vec<CopyFile> {
        let state = self.lock();
        let container = state.containers.get(name).unwrap_or_else(|| panic!("secret_files: no container {name:?}"));
        container.secret_files.clone()
    }

    /// Sets what [`info`](ContainerRuntime::info) answers from now on, in place of `amd64` on `linux` without an id.
    pub fn set_info(&self, info: RuntimeInfo) {
        self.lock().info = Some(info);
    }

    /// Makes the next call of `method` fail with `kind` and without effect. Several queue up, one per call.
    pub fn fail_next(&self, method: Method, kind: ErrorKind) {
        self.lock().fail_next.push((method, kind));
    }

    /// Makes every call of `method` fail with `kind` and without effect, until
    /// [`clear_failures`](Self::clear_failures).
    pub fn fail_always(&self, method: Method, kind: ErrorKind) {
        self.lock().fail_always.push((method, kind));
    }

    /// Drops every scripted failure, of [`fail_next`](Self::fail_next) and [`fail_always`](Self::fail_always).
    pub fn clear_failures(&self) {
        let mut state = self.lock();
        state.fail_next.clear();
        state.fail_always.clear();
    }

    /// Every call so far, in order, failed ones too.
    pub fn calls(&self) -> Vec<Call> {
        self.lock().calls.clone()
    }

    /// Runs `change` on the container `name` for the script method `what`, which panics without one.
    fn change(&self, name: &str, what: &str, change: impl FnOnce(&mut FakeContainer)) {
        let mut state = self.lock();
        change(state.containers.get_mut(name).unwrap_or_else(|| panic!("{what}: no container {name:?}")));
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Records `call` and returns the state, or the scripted failure of its method.
    fn enter(&self, call: Call) -> Result<MutexGuard<'_, State>, ContainerError> {
        let mut state = self.lock();
        let method = call.method();
        state.calls.push(call);
        if let Some(at) = state.fail_next.iter().position(|(m, _)| *m == method) {
            let (_, kind) = state.fail_next.remove(at);
            return Err(ContainerError::new(kind, format!("scripted failure of {method:?}")));
        }
        if let Some((_, kind)) = state.fail_always.iter().find(|(m, _)| *m == method) {
            return Err(ContainerError::new(*kind, format!("scripted failure of {method:?}")));
        }
        Ok(state)
    }
}

fn conflict(message: String) -> ContainerError {
    ContainerError::new(ErrorKind::Conflict, message)
}

/// The volumes, bind mounts and tmpfs mounts of `spec`.
fn mount_targets(spec: &ContainerSpec) -> Vec<MountTarget> {
    spec.mounts
        .iter()
        .map(|m| MountTarget::new(&m.target, Mounted::Mount { writable: !m.read_only }))
        .chain(spec.tmpfs.iter().map(|t| MountTarget::new(&t.target, Mounted::Tmpfs)))
        .collect()
}

fn has(labels: &BTreeMap<String, String>, label: &Label) -> bool {
    labels.get(&label.key) == Some(&label.value)
}

/// Whether `spec` attaches its container to the network `network`.
fn attached(spec: &ContainerSpec, network: &str) -> bool {
    matches!(&spec.network, Networking::Attach(attached) if attached.iter().any(|a| a.name == network))
}

/// So that a host gives it as it is, such as to [`ContainerActor::generic`](crate::ContainerActor::generic).
impl From<FakeRuntime> for std::sync::Arc<dyn ContainerRuntime> {
    fn from(runtime: FakeRuntime) -> Self {
        std::sync::Arc::new(runtime)
    }
}

#[async_trait]
impl ContainerRuntime for FakeRuntime {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        let call = Call::Create(Box::new(spec.clone()));
        if let Err(error) = spec.check_sysctls().and_then(|()| spec.check_ulimits()).and_then(|()| spec.check_runtime())
        {
            self.lock().calls.push(call);
            return Err(error);
        }
        let mut state = self.enter(call)?;
        if let Some(found) = state.containers.get(&spec.name) {
            spec.check_owner(found.spec.labels.get(PREFIX_LABEL))?;
            if !found.status.lost_secret_files() {
                return Ok(());
            }
            // Its command never ran: made again below.
            state.end_follows(&spec.name);
        }
        state.made += 1;
        let container = FakeContainer {
            id: format!("fake-{}", state.made),
            spec: spec.clone(),
            status: ContainerStatus::Created,
            logs: Vec::new(),
            files: BTreeMap::new(),
            dirs: BTreeMap::new(),
            secret_files: Vec::new(),
        };
        state.containers.insert(spec.name.clone(), container);
        Ok(())
    }

    async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        let mut state = self.enter(Call::CopyIn { name: name.into(), files: files.to_vec() })?;
        let container = state.containers.get_mut(name).ok_or_else(|| conflict(format!("no container {name}")))?;
        if container.status != ContainerStatus::Created {
            return Err(conflict(format!("container {name} is {:?}, not created", container.status)));
        }
        let spec = &container.spec;
        let mounts = mount_targets(spec);
        let mut placed = Vec::with_capacity(files.len());
        for file in files {
            let (parts, _) = place(name, &file.path, spec.read_only_root, &mounts)?;
            let path = format!("/{}", parts.join("/"));
            placed.push(CopyFile { path, ..file.clone() });
        }
        for file in placed {
            container.files.insert(file.path.clone(), file);
        }
        Ok(())
    }

    async fn make_dirs(&self, name: &str, dirs: &[CopyDir]) -> Result<(), ContainerError> {
        let mut state = self.enter(Call::MakeDirs { name: name.into(), dirs: dirs.to_vec() })?;
        let container = state.containers.get_mut(name).ok_or_else(|| conflict(format!("no container {name}")))?;
        if container.status != ContainerStatus::Created {
            return Err(conflict(format!("container {name} is {:?}, not created", container.status)));
        }
        let mounts = mount_targets(&container.spec);
        let read_only_root = container.spec.read_only_root;
        let mut to_make = ToMake::default();
        for (parts, mode) in named(name, dirs, read_only_root, &mounts)? {
            let found = ready(walk(name, &parts, |path| std::future::ready(container.stat(&path))))?;
            to_make.add(name, found, mode)?;
        }
        for make in to_make.finish(name, read_only_root, &mounts)? {
            container.dirs.insert(format!("/{}", make.parts.join("/")), make.mode);
        }
        Ok(())
    }

    async fn start(&self, name: &str) -> Result<(), ContainerError> {
        let mut state = self.enter(Call::Start(name.into()))?;
        let container = state.containers.get_mut(name).ok_or_else(|| conflict(format!("no container {name}")))?;
        if container.status == ContainerStatus::Created {
            container.status = ContainerStatus::Running;
        }
        Ok(())
    }

    async fn start_with_files(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        let listed = files.iter().map(|file| (file.path.clone(), file.contents.len())).collect();
        let mut state = self.enter(Call::StartWithFiles { name: name.into(), files: listed })?;
        let container = state.containers.get_mut(name).ok_or_else(|| conflict(format!("no container {name}")))?;
        if container.status != ContainerStatus::Created {
            return Ok(()); // running or ended: a container runs at most once
        }
        if !container.spec.secret_files && !files.is_empty() {
            return Err(ContainerError::new(
                ErrorKind::InvalidSpec,
                format!("start {name}: the container was made without secret_files"),
            ));
        }
        let paths = secret_paths(name, files, &mount_targets(&container.spec))?;
        container.secret_files =
            files.iter().zip(paths).map(|(file, path)| CopyFile { path, ..file.clone() }).collect();
        container.status = ContainerStatus::Running;
        Ok(())
    }

    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        let state = self.enter(Call::Inspect(name.into()))?;
        Ok(state.containers.get(name).map_or(ContainerStatus::Missing, |container| container.status.clone()))
    }

    async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError> {
        let state = self.enter(Call::Logs { name: name.into(), tail_lines })?;
        let container = state.containers.get(name).ok_or_else(|| conflict(format!("no container {name}")))?;
        let start = container.logs.len().saturating_sub(tail_lines as usize);
        Ok(container.logs[start..].iter().map(|line| format!("{}\n", line.text)).collect())
    }

    async fn logs_since(
        &self,
        name: &str,
        cursor: Option<LogCursor>,
        max_lines: u32,
    ) -> Result<LogPage, ContainerError> {
        let state = self.enter(Call::LogsSince { name: name.into(), cursor, max_lines })?;
        check_max_lines(name, max_lines)?;
        let container = state.containers.get(name).ok_or_else(|| conflict(format!("no container {name}")))?;
        // Every line: the pager drops those before the cursor's second, as it does for Docker.
        Ok(page(container.logs.iter().cloned(), cursor, max_lines))
    }

    async fn logs_tail(&self, name: &str, max_lines: u32) -> Result<Vec<FollowedLine>, ContainerError> {
        let state = self.enter(Call::LogsTail { name: name.into(), max_lines })?;
        check_max_lines(name, max_lines)?;
        let container = state.containers.get(name).ok_or_else(|| conflict(format!("no container {name}")))?;
        let mut tail = Tail::new(None, max_lines);
        container.logs.iter().cloned().for_each(|line| tail.push(line));
        Ok(tail.finish())
    }

    async fn follow_logs(&self, name: &str, cursor: Option<LogCursor>) -> Result<LogFollow, ContainerError> {
        let mut state = self.enter(Call::FollowLogs { name: name.into(), cursor })?;
        let container = state.containers.get(name).ok_or_else(|| conflict(format!("no container {name}")))?;
        let (pending, ended) = match container.status {
            ContainerStatus::Created => (VecDeque::new(), true),
            ContainerStatus::Running => (container.logs.iter().cloned().collect(), false),
            _ => (container.logs.iter().cloned().collect(), true),
        };
        let id = state.next_follow;
        state.next_follow += 1;
        state.follows.insert(id, OpenFollow { name: name.into(), pending, ended, error: None, waker: None });
        drop(state);
        let follow =
            FakeFollow { state: Arc::clone(&self.state), id, name: name.into(), counter: Counter::new(cursor) };
        Ok(Box::pin(follow))
    }

    async fn copy_out(&self, name: &str, path: &str, limits: CopyLimits) -> Result<CopyOut, ContainerError> {
        let state = self.enter(Call::CopyOut { name: name.into(), path: path.into(), limits })?;
        let mut collector = Collector::new(name, path, limits)?;
        let container = state.containers.get(name).ok_or_else(|| conflict(format!("no container {name}")))?;
        let ended = matches!(container.status, ContainerStatus::Exited { .. } | ContainerStatus::Failed { .. });
        let mounts = mount_targets(&container.spec);
        let root = collector.root().to_owned();
        let root: Vec<&str> = root.split('/').skip(1).collect();
        let on_tmpfs = |parts: &[&str]| deepest_mount(parts, &mounts).is_some_and(|m| m.mounted == Mounted::Tmpfs);
        let shown = |parts: &[&str]| parts.starts_with(&root) && !(ended && on_tmpfs(parts));
        // Files, and `None` for the folders: those `make_dirs` made and the parents of the files. Docker's archive walks
        // a folder part by part, itself first: `/out/a`, `/out/a/c`, `/out/a-b`.
        let mut entries: BTreeMap<Vec<&str>, Option<&CopyFile>> = BTreeMap::new();
        for file in container.files.values() {
            let parts: Vec<&str> = file.path.split('/').skip(1).collect();
            if shown(&parts) {
                entries.extend((root.len()..parts.len()).map(|len| (parts[..len].to_vec(), None)));
                entries.insert(parts, Some(file));
            }
        }
        let made = container.dirs.keys().map(|path| path.split('/').skip(1).collect::<Vec<_>>());
        entries.extend(made.filter(|parts| shown(parts)).map(|parts| (parts, None)));
        for (parts, file) in entries {
            // Named as in Docker's archive: relative to the folder that holds `path`.
            let entry = parts[root.len() - 1..].join("/");
            let Some(file) = file else {
                let Ok(go_on) = collector.offer(&entry, EntryKind::Folder, 0, 0, |_| Ok::<_, Infallible>(()));
                if !go_on {
                    break;
                }
                continue;
            };
            let size = file.contents.len() as u64;
            let Ok(go_on) = collector.offer(&entry, EntryKind::File, size, file.mode, |buf| {
                buf.copy_from_slice(&file.contents);
                Ok::<_, Infallible>(())
            });
            if !go_on {
                break;
            }
        }
        Ok(collector.finish())
    }

    async fn stop(&self, name: &str, grace: Duration) -> Result<(), ContainerError> {
        let mut state = self.enter(Call::Stop { name: name.into(), grace })?;
        if let Some(container) = state.containers.get_mut(name)
            && container.status == ContainerStatus::Running
        {
            container.status = ContainerStatus::Exited { code: STOPPED_CODE };
            state.end_follows(name);
        }
        Ok(())
    }

    async fn remove(&self, name: &str) -> Result<(), ContainerError> {
        let mut state = self.enter(Call::Remove(name.into()))?;
        state.containers.remove(name);
        state.end_follows(name);
        Ok(())
    }

    async fn list(&self, label: &Label) -> Result<Vec<ContainerSummary>, ContainerError> {
        let state = self.enter(Call::List(label.clone()))?;
        Ok(state
            .containers
            .iter()
            .filter(|(_, container)| has(&container.spec.labels, label))
            .map(|(name, container)| {
                let mut summary = ContainerSummary::new(name.clone(), container.status.clone());
                summary.id = Some(container.id.clone());
                summary
            })
            .collect())
    }

    async fn ensure_network(&self, spec: &NetworkSpec) -> Result<(), ContainerError> {
        let call = Call::EnsureNetwork(spec.clone());
        if let Err(error) = spec.check_isolation() {
            self.lock().calls.push(call);
            return Err(error);
        }
        let mut state = self.enter(call)?;
        match state.networks.get(&spec.name) {
            Some(existing) if existing.internal != spec.internal => Err(conflict(format!(
                "network {} exists with internal = {}, not {}",
                spec.name, existing.internal, spec.internal
            ))),
            Some(existing) if existing.isolated != spec.isolated => Err(conflict(format!(
                "network {} exists with isolated = {}, not {}",
                spec.name, existing.isolated, spec.isolated
            ))),
            Some(_) => Ok(()),
            None => {
                state.networks.insert(spec.name.clone(), spec.clone());
                Ok(())
            }
        }
    }

    async fn inspect_network(&self, name: &str) -> Result<Option<NetworkInfo>, ContainerError> {
        let state = self.enter(Call::InspectNetwork(name.into()))?;
        Ok(state.networks.get(name).map(|spec| NetworkInfo {
            internal: spec.internal,
            isolated: spec.isolated,
            labels: spec.labels.clone(),
            ..NetworkInfo::new(name)
        }))
    }

    async fn remove_network(&self, name: &str) -> Result<NetworkRemoval, ContainerError> {
        let mut state = self.enter(Call::RemoveNetwork(name.into()))?;
        if !state.networks.contains_key(name) {
            return Ok(NetworkRemoval::Absent);
        }
        let running = |c: &FakeContainer| c.status == ContainerStatus::Running && attached(&c.spec, name);
        if state.containers.values().any(running) {
            return Ok(NetworkRemoval::InUse);
        }
        state.networks.remove(name);
        Ok(NetworkRemoval::Removed)
    }

    async fn ensure_volume(&self, spec: &VolumeSpec) -> Result<(), ContainerError> {
        let mut state = self.enter(Call::EnsureVolume(spec.clone()))?;
        state.volumes.entry(spec.name.clone()).or_insert_with(|| spec.clone());
        Ok(())
    }

    async fn sweep(&self, label: &Label) -> Result<Swept, ContainerError> {
        let mut state = self.enter(Call::Sweep(label.clone()))?;
        let mut swept = Swept::default();
        state.containers.retain(|name, container| {
            let labelled = has(&container.spec.labels, label);
            if labelled {
                swept.containers.push(name.clone());
            }
            !labelled
        });
        let state = &mut *state;
        for name in &swept.containers {
            state.end_follows(name);
        }
        let user_of_network = |network: &str| {
            state
                .containers
                .iter()
                .find_map(|(name, container)| attached(&container.spec, network).then(|| name.clone()))
        };
        let mut networks = Vec::new();
        for (name, network) in &state.networks {
            if !has(&network.labels, label) {
                continue;
            }
            match user_of_network(name) {
                Some(user) => swept.skipped.push(Skipped::new(Resource::Network, name, format!("in use by {user}"))),
                None => networks.push(name.clone()),
            }
        }
        let user_of_volume = |volume: &str| {
            state.containers.iter().find_map(|(name, container)| {
                let mounted = container.spec.mounts.iter().any(|m| m.kind == MountKind::Volume && m.source == volume);
                mounted.then(|| name.clone())
            })
        };
        let mut volumes = Vec::new();
        for (name, volume) in &state.volumes {
            if !has(&volume.labels, label) {
                continue;
            }
            match user_of_volume(name) {
                Some(user) => swept.skipped.push(Skipped::new(Resource::Volume, name, format!("in use by {user}"))),
                None => volumes.push(name.clone()),
            }
        }
        for name in &networks {
            state.networks.remove(name);
        }
        for name in &volumes {
            state.volumes.remove(name);
        }
        swept.networks = networks;
        swept.volumes = volumes;
        Ok(swept)
    }

    async fn info(&self) -> Result<RuntimeInfo, ContainerError> {
        let state = self.enter(Call::Info)?;
        Ok(state.info.clone().unwrap_or_else(|| RuntimeInfo::new("amd64", "linux")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mount, NetworkAttachment, PullPolicy, Tmpfs, Ulimit};

    /// Runs a future of the fake, which never waits: it is ready at its first poll.
    fn now<T>(future: impl Future<Output = T>) -> T {
        match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("the fake waited"),
        }
    }

    fn labelled(name: &str, run: &str) -> ContainerSpec {
        let mut spec = ContainerSpec::new(name, "alpine:3");
        spec.labels.insert("run".into(), run.into());
        spec
    }

    fn started(fake: &FakeRuntime, name: &str) {
        now(fake.create(&ContainerSpec::new(name, "alpine:3"))).unwrap();
        now(fake.start(name)).unwrap();
    }

    fn kind<T: std::fmt::Debug>(result: Result<T, ContainerError>) -> ErrorKind {
        result.unwrap_err().kind
    }

    #[test]
    fn a_host_calls_every_method_through_a_trait_object() {
        let runtime: Arc<dyn ContainerRuntime> = Arc::new(FakeRuntime::new());
        let run = Label::new("run", "r1");
        now(runtime.ensure_network(&NetworkSpec::new("net"))).unwrap();
        now(runtime.ensure_volume(&VolumeSpec::new("vol"))).unwrap();
        now(runtime.create(&labelled("job-1", "r1"))).unwrap();
        now(runtime.copy_in("job-1", &[CopyFile::new("/etc/job", "x")])).unwrap();
        now(runtime.start("job-1")).unwrap();
        assert_eq!(now(runtime.inspect("job-1")).unwrap(), ContainerStatus::Running);
        assert_eq!(now(runtime.logs("job-1", 10)).unwrap(), "");
        let mut listed = ContainerSummary::new("job-1", ContainerStatus::Running);
        listed.id = Some("fake-1".into());
        assert_eq!(now(runtime.list(&run)).unwrap(), [listed]);
        now(runtime.stop("job-1", Duration::from_secs(1))).unwrap();
        now(runtime.remove("job-1")).unwrap();
        assert_eq!(now(runtime.sweep(&run)).unwrap(), Swept::default());
    }

    #[test]
    fn a_container_made_again_under_its_name_has_another_id() {
        let fake = FakeRuntime::new();
        let id = || now(fake.list(&Label::new("run", "r1"))).unwrap().remove(0).id.unwrap();
        now(fake.create(&labelled("job-1", "r1"))).unwrap();
        let first = id();
        now(fake.create(&labelled("job-1", "r1"))).unwrap();
        now(fake.start("job-1")).unwrap();
        assert_eq!(id(), first, "the same container");
        now(fake.remove("job-1")).unwrap();
        now(fake.create(&labelled("job-1", "r1"))).unwrap();
        assert_ne!(id(), first);
    }

    #[test]
    fn a_repeated_create_keeps_the_first_container() {
        let fake = FakeRuntime::new();
        let first = ContainerSpec::new("job-1", "alpine:3");
        let second = ContainerSpec::new("job-1", "busybox:1");
        now(fake.create(&first)).unwrap();
        now(fake.start("job-1")).unwrap();
        now(fake.create(&second)).unwrap();
        let state = fake.lock();
        assert_eq!(state.containers.len(), 1);
        assert_eq!(state.containers["job-1"].spec, first);
        assert_eq!(state.containers["job-1"].status, ContainerStatus::Running, "not replaced");
    }

    #[test]
    fn a_repeated_start_does_not_run_an_ended_container_again() {
        let fake = FakeRuntime::new();
        started(&fake, "exited");
        fake.exit_with("exited", ContainerStatus::Exited { code: 0 });
        now(fake.start("exited")).unwrap();
        assert_eq!(now(fake.inspect("exited")).unwrap(), ContainerStatus::Exited { code: 0 });

        let failed = ContainerStatus::Failed { code: Some(137), reason: "out of memory".into() };
        started(&fake, "failed");
        fake.exit_with("failed", failed.clone());
        now(fake.start("failed")).unwrap();
        assert_eq!(now(fake.inspect("failed")).unwrap(), failed);

        started(&fake, "running");
        now(fake.start("running")).unwrap();
        assert_eq!(now(fake.inspect("running")).unwrap(), ContainerStatus::Running);
    }

    #[test]
    fn stopping_a_running_container_exits_it_and_a_created_one_stays() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        now(fake.stop("job-1", Duration::from_secs(10))).unwrap();
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Exited { code: 143 });
        now(fake.stop("job-1", Duration::from_secs(10))).unwrap();
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Exited { code: 143 }, "keeps its end");

        now(fake.create(&ContainerSpec::new("job-2", "alpine:3"))).unwrap();
        now(fake.stop("job-2", Duration::ZERO)).unwrap();
        assert_eq!(now(fake.inspect("job-2")).unwrap(), ContainerStatus::Created);
    }

    #[test]
    fn removing_and_stopping_what_is_gone_is_ok() {
        let fake = FakeRuntime::new();
        now(fake.stop("gone", Duration::ZERO)).unwrap();
        now(fake.remove("gone")).unwrap();
        started(&fake, "job-1");
        now(fake.remove("job-1")).unwrap();
        now(fake.remove("job-1")).unwrap();
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Missing);
    }

    #[test]
    fn calls_on_a_missing_container_conflict_and_inspect_reports_it_missing() {
        let fake = FakeRuntime::new();
        let error = now(fake.start("gone")).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Conflict);
        assert!(!error.is_retryable());
        assert_eq!(kind(now(fake.copy_in("gone", &[]))), ErrorKind::Conflict);
        assert_eq!(kind(now(fake.logs("gone", 5))), ErrorKind::Conflict);
        assert_eq!(now(fake.inspect("gone")).unwrap(), ContainerStatus::Missing);
    }

    #[test]
    fn copy_in_writes_only_into_a_created_container() {
        let fake = FakeRuntime::new();
        now(fake.create(&ContainerSpec::new("job-1", "alpine:3"))).unwrap();
        let files = [CopyFile::new("/work/input.json", "{}")];
        now(fake.copy_in("job-1", &files)).unwrap();
        now(fake.copy_in("job-1", &files)).unwrap();
        assert_eq!(fake.lock().containers["job-1"].files.len(), 1, "the same file again");

        now(fake.start("job-1")).unwrap();
        let late = [CopyFile::new("/work/late", "x")];
        assert_eq!(kind(now(fake.copy_in("job-1", &late))), ErrorKind::Conflict);
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        assert_eq!(kind(now(fake.copy_in("job-1", &late))), ErrorKind::Conflict);
        assert!(!fake.lock().containers["job-1"].files.contains_key("/work/late"), "no file written");
        assert_eq!(fake.calls()[1], Call::CopyIn { name: "job-1".into(), files: files.to_vec() });
    }

    #[test]
    fn copy_in_refuses_a_relative_path_and_the_read_only_root() {
        let fake = FakeRuntime::new();
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.read_only_root = true;
        spec.mounts.push(Mount::new(MountKind::Volume, "work", "/work"));
        now(fake.create(&spec)).unwrap();
        assert_eq!(kind(now(fake.copy_in("job-1", &[CopyFile::new("work/a", "x")]))), ErrorKind::InvalidSpec);
        let root = [CopyFile::new("/work/a", "x"), CopyFile::new("/workspace/b", "x")];
        assert_eq!(kind(now(fake.copy_in("job-1", &root))), ErrorKind::InvalidSpec);
        assert!(fake.lock().containers["job-1"].files.is_empty(), "all or nothing");
        now(fake.copy_in("job-1", &[CopyFile::new("/work/a", "x")])).unwrap();
    }

    #[test]
    fn copy_in_refuses_a_parent_part_and_a_read_only_mount() {
        let fake = FakeRuntime::new();
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        let mut input = Mount::new(MountKind::Bind, "/srv/in", "/in");
        input.read_only = true;
        spec.mounts = vec![input, Mount::new(MountKind::Volume, "out", "/in/out")];
        now(fake.create(&spec)).unwrap();
        let parent = [CopyFile::new("/work/../etc/passwd", "x")];
        assert_eq!(kind(now(fake.copy_in("job-1", &parent))), ErrorKind::InvalidSpec);
        assert_eq!(kind(now(fake.copy_in("job-1", &[CopyFile::new("/in/a", "x")]))), ErrorKind::InvalidSpec);
        assert!(fake.lock().containers["job-1"].files.is_empty());
        now(fake.copy_in("job-1", &[CopyFile::new("/in/out/a", "x"), CopyFile::new("/etc/b", "x")])).unwrap();
    }

    #[test]
    fn copy_in_refuses_a_mount_target_on_any_root() {
        for read_only_root in [false, true] {
            let fake = FakeRuntime::new();
            let mut spec = ContainerSpec::new("job-1", "alpine:3");
            spec.read_only_root = read_only_root;
            spec.mounts.push(Mount::new(MountKind::Volume, "work", "/work"));
            now(fake.create(&spec)).unwrap();
            for exact in ["/work", "/work/"] {
                let files = [CopyFile::new("/work/a", "x"), CopyFile::new(exact, "x")];
                assert_eq!(
                    kind(now(fake.copy_in("job-1", &files))),
                    ErrorKind::InvalidSpec,
                    "{exact} {read_only_root}"
                );
            }
            assert!(fake.lock().containers["job-1"].files.is_empty(), "nothing written");
        }
    }

    #[test]
    fn copy_in_refuses_a_tmpfs_path_and_the_root_path_on_a_writable_root() {
        let fake = FakeRuntime::new();
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.tmpfs.push(Tmpfs::new("/scratch"));
        now(fake.create(&spec)).unwrap();
        for bad in ["/scratch/c", "/scratch", "/", "/./"] {
            let files = [CopyFile::new("/etc/a", "x"), CopyFile::new(bad, "x")];
            assert_eq!(kind(now(fake.copy_in("job-1", &files))), ErrorKind::InvalidSpec, "{bad}");
        }
        assert!(fake.lock().containers["job-1"].files.is_empty(), "nothing written");
    }

    #[test]
    fn copy_in_keeps_one_file_under_two_spellings() {
        let fake = FakeRuntime::new();
        now(fake.create(&ContainerSpec::new("job-1", "alpine:3"))).unwrap();
        now(fake.copy_in("job-1", &[CopyFile::new("/work/./a", "first")])).unwrap();
        now(fake.copy_in("job-1", &[CopyFile::new("/work/a", "second")])).unwrap();
        let files = &fake.lock().containers["job-1"].files;
        assert_eq!(files.keys().collect::<Vec<_>>(), ["/work/a"]);
        assert_eq!((files["/work/a"].path.as_str(), files["/work/a"].contents.as_slice()), ("/work/a", &b"second"[..]));
    }

    #[test]
    fn logs_return_the_tail() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.set_logs("job-1", "one\ntwo\nthree\n");
        assert_eq!(now(fake.logs("job-1", 2)).unwrap(), "two\nthree\n");
        assert_eq!(now(fake.logs("job-1", 10)).unwrap(), "one\ntwo\nthree\n");
        assert_eq!(now(fake.logs("job-1", 0)).unwrap(), "");
    }

    fn texts(page: &LogPage) -> Vec<(LogStream, &str)> {
        page.lines.iter().map(|line| (line.stream, line.text.as_str())).collect()
    }

    #[test]
    fn scripted_log_lines_are_paged_and_read_by_logs() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        let time = cicada::time::from_micros(1_764_000_000_000_000);
        fake.push_log("job-1", LogLine::new(time, LogStream::Out, "one"));
        fake.push_log("job-1", LogLine::new(time, LogStream::Err, "two"));
        fake.push_log("job-1", LogLine::new(time, LogStream::Out, "three"));
        let first = now(fake.logs_since("job-1", None, 2)).unwrap();
        assert_eq!(texts(&first), [(LogStream::Out, "one"), (LogStream::Err, "two")]);
        assert_eq!(first.lines[0].time, time);
        let second = now(fake.logs_since("job-1", Some(first.next), 2)).unwrap();
        assert_eq!(texts(&second), [(LogStream::Out, "three")]);
        let empty = now(fake.logs_since("job-1", Some(second.next), 2)).unwrap();
        assert_eq!(empty, LogPage::new(Vec::new(), second.next), "an empty page keeps the cursor");
        assert_eq!(now(fake.logs("job-1", 10)).unwrap(), "one\ntwo\nthree\n");
        // A cursor kept as JSON reads the same page.
        let stored: LogCursor = serde_json::from_str(&serde_json::to_string(&first.next).unwrap()).unwrap();
        assert_eq!(now(fake.logs_since("job-1", Some(stored), 2)).unwrap(), second);
    }

    #[test]
    fn set_logs_gives_out_lines_at_the_epoch_to_both_calls() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.set_logs("job-1", "one\ntwo\n");
        let page = now(fake.logs_since("job-1", None, 10)).unwrap();
        assert_eq!(texts(&page), [(LogStream::Out, "one"), (LogStream::Out, "two")]);
        assert!(page.lines.iter().all(|line| line.time.timestamp() == 0));
        assert_eq!(now(fake.logs("job-1", 1)).unwrap(), "two\n");
        // A pushed line follows the set ones; set_logs replaces them all.
        fake.push_log("job-1", LogLine::new(cicada::time::from_micros(5_000_000), LogStream::Err, "three"));
        assert_eq!(now(fake.logs("job-1", 10)).unwrap(), "one\ntwo\nthree\n");
        fake.set_logs("job-1", "four");
        assert_eq!(texts(&now(fake.logs_since("job-1", None, 10)).unwrap()), [(LogStream::Out, "four")]);
    }

    #[test]
    fn logs_since_of_a_missing_or_created_container_and_a_bad_page_size() {
        let fake = FakeRuntime::new();
        assert_eq!(kind(now(fake.logs_since("gone", None, 5))), ErrorKind::Conflict);
        now(fake.create(&ContainerSpec::new("job-1", "alpine:3"))).unwrap();
        assert_eq!(now(fake.logs_since("job-1", None, 5)).unwrap(), LogPage::new(Vec::new(), "0:0".parse().unwrap()));
        for bad in [0, 1001] {
            assert_eq!(kind(now(fake.logs_since("job-1", None, bad))), ErrorKind::InvalidSpec, "{bad}");
        }
        assert!(now(fake.logs_since("job-1", None, crate::LOG_PAGE_MAX)).is_ok());
    }

    #[test]
    fn a_scripted_failure_of_logs_since_is_recorded() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.set_logs("job-1", "one");
        fake.fail_next(Method::LogsSince, ErrorKind::DaemonUnavailable);
        let cursor: LogCursor = "0:0".parse().unwrap();
        assert_eq!(kind(now(fake.logs_since("job-1", Some(cursor), 3))), ErrorKind::DaemonUnavailable);
        assert_eq!(now(fake.logs_since("job-1", Some(cursor), 3)).unwrap().lines.len(), 1);
        let call = Call::LogsSince { name: "job-1".into(), cursor: Some(cursor), max_lines: 3 };
        assert_eq!(fake.calls().iter().filter(|c| **c == call).count(), 2);
    }

    /// A line of `text` on stdout at Unix second `second`.
    fn line(second: i64, text: &str) -> LogLine {
        LogLine::new(cicada::time::from_micros(second * 1_000_000), LogStream::Out, text)
    }

    /// The next item of `follow` if there is one now: `Pending` when it waits.
    fn poll(follow: &mut LogFollow) -> Poll<Option<Result<FollowedLine, ContainerError>>> {
        follow.as_mut().poll_next(&mut Context::from_waker(Waker::noop()))
    }

    /// The lines `follow` gives until it ends; it must not wait.
    fn to_end(follow: &mut LogFollow) -> Vec<FollowedLine> {
        let mut lines = Vec::new();
        loop {
            match poll(follow) {
                Poll::Ready(Some(item)) => lines.push(item.unwrap()),
                Poll::Ready(None) => return lines,
                Poll::Pending => panic!("the follow waits after {lines:?}"),
            }
        }
    }

    fn followed_texts(lines: &[FollowedLine]) -> Vec<&str> {
        lines.iter().map(|followed| followed.line.text.as_str()).collect()
    }

    /// Scenario: Following a running container.
    #[test]
    fn a_follow_gives_the_lines_there_are_then_each_new_one_and_ends_with_the_container() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        for (second, text) in [(100, "1"), (100, "2"), (101, "3")] {
            fake.push_log("job-1", line(second, text));
        }
        let mut follow = now(fake.follow_logs("job-1", None)).unwrap();
        let mut lines = Vec::new();
        for _ in 0..3 {
            let Poll::Ready(Some(Ok(followed))) = poll(&mut follow) else { panic!("a line") };
            lines.push(followed);
        }
        assert!(poll(&mut follow).is_pending(), "it waits for the next line");
        fake.push_log("job-1", line(101, "4"));
        fake.push_log("job-1", line(102, "5"));
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        lines.extend(to_end(&mut follow));
        assert_eq!(followed_texts(&lines), ["1", "2", "3", "4", "5"]);
        let nexts: Vec<String> = lines.iter().map(|followed| followed.next.to_string()).collect();
        assert_eq!(nexts, ["100:1", "100:2", "101:1", "101:2", "102:1"]);
        // Scenario: Reading an ended follow again.
        assert!(matches!(poll(&mut follow), Poll::Ready(None)), "an ended follow stays ended");
        assert_eq!(fake.calls().last(), Some(&Call::FollowLogs { name: "job-1".into(), cursor: None }));
    }

    /// Scenario: Going on from a kept cursor.
    #[test]
    fn a_follow_from_a_kept_cursor_starts_after_it_as_logs_since_does() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        for (second, text) in [(100, "1"), (100, "2"), (100, "3"), (100, "4"), (101, "5")] {
            fake.push_log("job-1", line(second, text));
        }
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        let all = to_end(&mut now(fake.follow_logs("job-1", None)).unwrap());
        let kept: LogCursor = serde_json::from_str(&serde_json::to_string(&all[2].next).unwrap()).unwrap();
        let rest = to_end(&mut now(fake.follow_logs("job-1", Some(kept))).unwrap());
        assert_eq!(followed_texts(&rest), ["4", "5"]);
        assert_eq!(rest, all[3..]);
        let page = now(fake.logs_since("job-1", Some(kept), 2)).unwrap();
        assert_eq!(page.lines, [rest[0].line.clone(), rest[1].line.clone()]);
        assert_eq!(page.next, rest[1].next, "both calls give one cursor after a line");
    }

    /// Scenario: A missing and a created container.
    #[test]
    fn a_follow_of_a_missing_container_conflicts_and_of_a_created_one_ends_at_once() {
        let fake = FakeRuntime::new();
        let error = now(fake.follow_logs("gone", None)).err().expect("no follow");
        assert_eq!(error.kind, ErrorKind::Conflict, "{error}");
        now(fake.create(&ContainerSpec::new("job-1", "alpine:3"))).unwrap();
        let mut follow = now(fake.follow_logs("job-1", None)).unwrap();
        now(fake.start("job-1")).unwrap();
        fake.push_log("job-1", line(100, "late"));
        assert!(to_end(&mut follow).is_empty());
    }

    /// Scenario: A container removed during the follow.
    #[test]
    fn a_follow_of_a_removed_container_gives_the_lines_before_and_ends() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.push_log("job-1", line(100, "before"));
        let mut follow = now(fake.follow_logs("job-1", None)).unwrap();
        assert!(matches!(poll(&mut follow), Poll::Ready(Some(Ok(_)))));
        assert!(poll(&mut follow).is_pending());
        fake.push_log("job-1", line(101, "last"));
        now(fake.remove("job-1")).unwrap();
        assert_eq!(followed_texts(&to_end(&mut follow)), ["last"]);
        // A sweep and a stop end a follow the same way.
        for end in ["sweep", "stop"] {
            let spec = labelled(end, "r");
            now(fake.create(&spec)).unwrap();
            now(fake.start(end)).unwrap();
            let mut follow = now(fake.follow_logs(end, None)).unwrap();
            assert!(poll(&mut follow).is_pending(), "{end}");
            if end == "sweep" {
                now(fake.sweep(&Label::new("run", "r"))).unwrap();
            } else {
                now(fake.stop(end, Duration::from_secs(1))).unwrap();
            }
            assert!(to_end(&mut follow).is_empty(), "{end}");
        }
    }

    /// Scenario: A log that can never be read, as the fake scripts it.
    #[test]
    fn a_failed_follow_gives_the_error_in_place_of_its_lines_and_ends() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.push_log("job-1", line(100, "unread"));
        let mut follow = now(fake.follow_logs("job-1", None)).unwrap();
        fake.fail_follows("job-1", ErrorKind::Unsupported);
        let Poll::Ready(Some(Err(error))) = poll(&mut follow) else { panic!("an error first") };
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert!(to_end(&mut follow).is_empty());
        // Later follows are not affected.
        assert_eq!(followed_texts(&to_end_or_wait(&mut now(fake.follow_logs("job-1", None)).unwrap())), ["unread"]);
    }

    /// The lines `follow` gives until it ends or waits.
    fn to_end_or_wait(follow: &mut LogFollow) -> Vec<FollowedLine> {
        let mut lines = Vec::new();
        while let Poll::Ready(Some(item)) = poll(follow) {
            lines.push(item.unwrap());
        }
        lines
    }

    #[test]
    fn a_follower_goes_on_from_its_last_cursor_after_a_broken_read() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.push_log("job-1", line(100, "1"));
        fake.push_log("job-1", line(100, "2"));
        let mut follow = now(fake.follow_logs("job-1", None)).unwrap();
        let Poll::Ready(Some(Ok(first))) = poll(&mut follow) else { panic!("a line") };
        fake.fail_follows("job-1", ErrorKind::DaemonUnavailable);
        fake.push_log("job-1", line(100, "3"));
        let Poll::Ready(Some(Err(error))) = poll(&mut follow) else { panic!("the error") };
        assert!(error.is_retryable(), "{error}");
        assert!(matches!(poll(&mut follow), Poll::Ready(None)));
        drop(follow);
        let mut again = now(fake.follow_logs("job-1", Some(first.next))).unwrap();
        fake.push_log("job-1", line(101, "4"));
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        assert_eq!(followed_texts(&to_end(&mut again)), ["2", "3", "4"], "no gap and no repeat");
        assert_eq!(fake.lock().follows.len(), 1, "an ended follow stays open until dropped");
        drop(again);
        assert!(fake.lock().follows.is_empty(), "a dropped follow is closed");
    }

    #[test]
    fn a_scripted_failure_of_follow_logs_fails_the_call_and_set_logs_changes_only_later_ones() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.set_logs("job-1", "one");
        fake.fail_next(Method::FollowLogs, ErrorKind::DaemonUnavailable);
        let error = now(fake.follow_logs("job-1", None)).err().expect("no follow");
        assert_eq!(error.kind, ErrorKind::DaemonUnavailable, "{error}");
        let mut follow = now(fake.follow_logs("job-1", None)).unwrap();
        fake.set_logs("job-1", "two");
        assert_eq!(followed_texts(&to_end_or_wait(&mut follow)), ["one"]);
        assert_eq!(followed_texts(&to_end_or_wait(&mut now(fake.follow_logs("job-1", None)).unwrap())), ["two"]);
        let call = Call::FollowLogs { name: "job-1".into(), cursor: None };
        assert_eq!(fake.calls().iter().filter(|c| **c == call).count(), 3);
    }

    #[tokio::test]
    async fn a_follow_wakes_its_task_for_each_line_and_the_end() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        let mut follow = fake.follow_logs("job-1", None).await.unwrap();
        let reader = tokio::spawn(async move {
            let mut texts = Vec::new();
            while let Some(item) = std::future::poll_fn(|cx| follow.as_mut().poll_next(cx)).await {
                texts.push(item.unwrap().line.text);
            }
            texts
        });
        for i in 0..3 {
            tokio::task::yield_now().await;
            fake.push_log("job-1", line(100 + i, &i.to_string()));
        }
        tokio::task::yield_now().await;
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        assert_eq!(reader.await.unwrap(), ["0", "1", "2"]);
    }

    #[test]
    fn info_answers_amd64_on_linux_until_a_test_sets_another_machine() {
        let fake = FakeRuntime::new();
        assert_eq!(now(fake.info()).unwrap(), RuntimeInfo::new("amd64", "linux"));
        assert_eq!(now(fake.info()).unwrap().id, None);
        fake.set_info(RuntimeInfo::new("arm64", "linux"));
        assert_eq!(now(fake.info()).unwrap(), RuntimeInfo::new("arm64", "linux"));
        fake.set_info(RuntimeInfo::new("arm64", "linux").with_id("daemon-1"));
        assert_eq!(now(fake.info()).unwrap().id.as_deref(), Some("daemon-1"));
    }

    /// Scenario: A scripted machine and a daemon that stops answering.
    #[test]
    fn info_fails_as_scripted_and_records_every_call() {
        let fake = FakeRuntime::new();
        fake.set_info(RuntimeInfo::new("arm64", "linux"));
        fake.fail_next(Method::Info, ErrorKind::DaemonUnavailable);
        assert_eq!(kind(now(fake.info())), ErrorKind::DaemonUnavailable);
        assert_eq!(now(fake.info()).unwrap(), RuntimeInfo::new("arm64", "linux"));
        assert_eq!(fake.calls(), [Call::Info, Call::Info]);
        fake.fail_always(Method::Info, ErrorKind::Other);
        assert_eq!(kind(now(fake.info())), ErrorKind::Other);
        assert_eq!(kind(now(fake.info())), ErrorKind::Other);
        fake.clear_failures();
        assert_eq!(now(fake.info()).unwrap(), RuntimeInfo::new("arm64", "linux"));
    }

    /// Scenario: A repeated call changes nothing.
    #[test]
    fn a_repeated_info_changes_nothing() {
        let fake = FakeRuntime::new();
        now(fake.create(&ContainerSpec::new("job-1", "alpine:3"))).unwrap();
        let first = now(fake.info()).unwrap();
        assert_eq!(now(fake.info()).unwrap(), first);
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Created);
    }

    #[test]
    fn a_runtime_without_logs_since_copy_out_make_dirs_info_inspect_network_or_follow_logs_compiles_and_fails_with_unsupported()
     {
        /// A host's runtime written before `logs_since`, `copy_out`, `make_dirs`, `info`, `inspect_network` and
        /// `follow_logs`.
        struct Older;

        #[async_trait]
        impl ContainerRuntime for Older {
            async fn create(&self, _: &ContainerSpec) -> Result<(), ContainerError> {
                Ok(())
            }
            async fn copy_in(&self, _: &str, _: &[CopyFile]) -> Result<(), ContainerError> {
                Ok(())
            }
            async fn start(&self, _: &str) -> Result<(), ContainerError> {
                Ok(())
            }
            async fn inspect(&self, _: &str) -> Result<ContainerStatus, ContainerError> {
                Ok(ContainerStatus::Missing)
            }
            async fn logs(&self, _: &str, _: u32) -> Result<String, ContainerError> {
                Ok(String::new())
            }
            async fn stop(&self, _: &str, _: Duration) -> Result<(), ContainerError> {
                Ok(())
            }
            async fn remove(&self, _: &str) -> Result<(), ContainerError> {
                Ok(())
            }
            async fn list(&self, _: &Label) -> Result<Vec<ContainerSummary>, ContainerError> {
                Ok(Vec::new())
            }
            async fn ensure_network(&self, _: &NetworkSpec) -> Result<(), ContainerError> {
                Ok(())
            }
            async fn remove_network(&self, _: &str) -> Result<NetworkRemoval, ContainerError> {
                Ok(NetworkRemoval::Absent)
            }
            async fn ensure_volume(&self, _: &VolumeSpec) -> Result<(), ContainerError> {
                Ok(())
            }
            async fn sweep(&self, _: &Label) -> Result<Swept, ContainerError> {
                Ok(Swept::default())
            }
        }

        let runtime: Arc<dyn ContainerRuntime> = Arc::new(Older);
        let error = now(runtime.logs_since("job-1", None, 10)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert!(error.message.contains("not supported"), "{error}");
        let error = now(runtime.copy_out("job-1", "/out", CopyLimits::new(10, 100))).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert!(error.message.contains("not supported"), "{error}");
        let error = now(runtime.make_dirs("job-1", &[CopyDir::new("/out")])).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert!(error.message.contains("not supported"), "{error}");
        let error = now(runtime.info()).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert!(error.message.contains("not supported"), "{error}");
        let error = now(runtime.inspect_network("net")).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert!(error.message.contains("not supported"), "{error}");
        // Scenario: A runtime without it.
        let error = now(runtime.follow_logs("job-1", None)).err().expect("no follow");
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert!(error.message.contains("not supported"), "{error}");
    }

    /// Scenario: A missing network.
    #[test]
    fn inspect_network_of_a_missing_name_is_none_and_creates_nothing() {
        let fake = FakeRuntime::new();
        assert_eq!(now(fake.inspect_network("net")).unwrap(), None);
        assert_eq!(now(fake.inspect_network("net")).unwrap(), None);
        assert!(fake.lock().networks.is_empty());
        assert_eq!(fake.calls(), [Call::InspectNetwork("net".into()), Call::InspectNetwork("net".into())]);
    }

    /// Scenario: An isolated network with a label.
    #[test]
    fn inspect_network_reports_the_flags_and_labels_of_the_ensured_network() {
        let fake = FakeRuntime::new();
        let mut spec = NetworkSpec::new("net-w1");
        spec.internal = true;
        spec.isolated = true;
        spec.labels.insert("work".into(), "w1".into());
        now(fake.ensure_network(&spec)).unwrap();
        now(fake.ensure_network(&NetworkSpec::new("plain"))).unwrap();
        let info = now(fake.inspect_network("net-w1")).unwrap().unwrap();
        assert_eq!((info.name.as_str(), info.internal, info.isolated), ("net-w1", true, true));
        assert_eq!(info.labels, BTreeMap::from([("work".into(), "w1".into())]));
        assert_eq!(now(fake.inspect_network("plain")).unwrap(), Some(NetworkInfo::new("plain")));
        assert_eq!(now(fake.inspect_network("net-w")).unwrap(), None, "only the exact name");
    }

    #[test]
    fn inspect_network_fails_as_scripted_without_effect() {
        let fake = FakeRuntime::new();
        now(fake.ensure_network(&NetworkSpec::new("net"))).unwrap();
        fake.fail_next(Method::InspectNetwork, ErrorKind::DaemonUnavailable);
        assert_eq!(kind(now(fake.inspect_network("net"))), ErrorKind::DaemonUnavailable);
        assert_eq!(now(fake.inspect_network("net")).unwrap(), Some(NetworkInfo::new("net")));
        fake.fail_always(Method::InspectNetwork, ErrorKind::Other);
        assert_eq!(kind(now(fake.inspect_network("net"))), ErrorKind::Other);
        assert_eq!(fake.calls().len(), 4, "failed calls are recorded too");
    }

    fn dir(path: &str, mode: u32) -> CopyDir {
        CopyDir { mode, ..CopyDir::new(path) }
    }

    fn made(fake: &FakeRuntime) -> Vec<(String, u32)> {
        fake.lock().containers["job-1"].dirs.iter().map(|(path, mode)| (path.clone(), *mode)).collect()
    }

    fn created(fake: &FakeRuntime) {
        now(fake.create(&ContainerSpec::new("job-1", "alpine:3"))).unwrap();
    }

    #[test]
    fn make_dirs_makes_a_folder_and_its_parents_and_a_repeat_makes_nothing() {
        let fake = FakeRuntime::new();
        created(&fake);
        let dirs = [dir("/out", 0o777), dir("/tmp/./run/a/", 0o700)];
        now(fake.make_dirs("job-1", &dirs)).unwrap();
        now(fake.make_dirs("job-1", &dirs)).unwrap();
        let expected = [("/out", 0o777), ("/tmp", 0o755), ("/tmp/run", 0o755), ("/tmp/run/a", 0o700)];
        assert_eq!(made(&fake), expected.map(|(p, m)| (p.to_owned(), m)));
        assert_eq!(fake.calls()[1], Call::MakeDirs { name: "job-1".into(), dirs: dirs.to_vec() });
    }

    #[test]
    fn an_existing_folder_is_left_alone_and_gets_a_new_child() {
        let fake = FakeRuntime::new();
        created(&fake);
        now(fake.make_dirs("job-1", &[dir("/data", 0o700)])).unwrap();
        now(fake.make_dirs("job-1", &[dir("/data", 0o777), dir("/data/new", 0o777)])).unwrap();
        assert_eq!(made(&fake), [("/data".to_owned(), 0o700), ("/data/new".to_owned(), 0o777)]);
        // The parent of a held file is a folder too.
        now(fake.copy_in("job-1", &[CopyFile::new("/srv/a", "x")])).unwrap();
        now(fake.make_dirs("job-1", &[dir("/srv", 0o777), dir("/srv/b", 0o777)])).unwrap();
        assert!(!fake.lock().containers["job-1"].dirs.contains_key("/srv"), "an existing folder is not made");
    }

    #[test]
    fn a_file_at_the_path_or_a_parent_is_a_conflict_and_nothing_is_made() {
        let fake = FakeRuntime::new();
        created(&fake);
        now(fake.copy_in("job-1", &[CopyFile::new("/out", "x")])).unwrap();
        for path in ["/out", "/out/sub", "/out/./sub/deeper"] {
            let dirs = [dir("/ok", 0o777), dir(path, 0o777)];
            let error = now(fake.make_dirs("job-1", &dirs)).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Conflict, "{path}");
            assert!(error.message.contains("/out is a file, not a folder"), "{error}");
        }
        assert!(made(&fake).is_empty(), "nothing made");
        assert_eq!(fake.lock().containers["job-1"].files["/out"].contents, b"x", "the file is unchanged");
    }

    #[test]
    fn a_named_parent_keeps_its_own_mode_in_either_order() {
        for dirs in [[dir("/a/b", 0o755), dir("/a", 0o777)], [dir("/a", 0o777), dir("/a/b", 0o755)]] {
            let fake = FakeRuntime::new();
            created(&fake);
            now(fake.make_dirs("job-1", &dirs)).unwrap();
            assert_eq!(made(&fake), [("/a".to_owned(), 0o777), ("/a/b".to_owned(), 0o755)], "{dirs:?}");
        }
    }

    #[test]
    fn one_path_named_twice() {
        let fake = FakeRuntime::new();
        created(&fake);
        now(fake.make_dirs("job-1", &[dir("/out", 0o777), dir("/out/", 0o777)])).unwrap();
        assert_eq!(made(&fake), [("/out".to_owned(), 0o777)]);
        let two = [dir("/other", 0o777), dir("/other", 0o755)];
        assert_eq!(kind(now(fake.make_dirs("job-1", &two))), ErrorKind::InvalidSpec);
        assert_eq!(made(&fake).len(), 1, "nothing made");
    }

    #[test]
    fn a_bad_mode_and_a_late_or_missing_container() {
        let fake = FakeRuntime::new();
        created(&fake);
        let bad = [dir("/ok", 0o755), dir("/out", 0o10000)];
        assert_eq!(kind(now(fake.make_dirs("job-1", &bad))), ErrorKind::InvalidSpec);
        assert!(made(&fake).is_empty());
        now(fake.start("job-1")).unwrap();
        assert_eq!(kind(now(fake.make_dirs("job-1", &[dir("/out", 0o777)]))), ErrorKind::Conflict);
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        assert_eq!(kind(now(fake.make_dirs("job-1", &[dir("/out", 0o777)]))), ErrorKind::Conflict);
        assert!(made(&fake).is_empty());
        assert_eq!(kind(now(fake.make_dirs("gone", &[dir("/out", 0o777)]))), ErrorKind::Conflict);
    }

    #[test]
    fn make_dirs_follows_the_path_rule_of_copy_in() {
        let fake = FakeRuntime::new();
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.read_only_root = true;
        spec.mounts.push(Mount::new(MountKind::Volume, "work", "/work"));
        spec.tmpfs.push(Tmpfs::new("/work/tmp"));
        now(fake.create(&spec)).unwrap();
        for bad in ["/etc/x", "/work", "/work/tmp/x", "work/a", "/", "/work/../etc"] {
            let dirs = [dir("/work/cache", 0o777), dir(bad, 0o777)];
            let error = now(fake.make_dirs("job-1", &dirs)).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidSpec, "{bad}");
            assert!(error.message.starts_with("make folders in job-1: "), "{error}");
        }
        assert!(made(&fake).is_empty(), "nothing made");
        now(fake.make_dirs("job-1", &[dir("/work/cache", 0o777)])).unwrap();
        assert_eq!(made(&fake), [("/work/cache".to_owned(), 0o777)], "the volume's root is a folder");
    }

    #[test]
    fn a_scripted_failure_of_make_dirs_is_recorded_and_makes_nothing() {
        let fake = FakeRuntime::new();
        created(&fake);
        fake.fail_next(Method::MakeDirs, ErrorKind::DaemonUnavailable);
        let dirs = [dir("/out", 0o777)];
        assert_eq!(kind(now(fake.make_dirs("job-1", &dirs))), ErrorKind::DaemonUnavailable);
        assert!(made(&fake).is_empty());
        now(fake.make_dirs("job-1", &dirs)).unwrap();
        let call = Call::MakeDirs { name: "job-1".into(), dirs: dirs.to_vec() };
        assert_eq!(fake.calls().iter().filter(|c| **c == call).count(), 2);
    }

    const ROOMY: CopyLimits = CopyLimits::new(100, 1 << 20);

    fn with_mode(path: &str, contents: &str, mode: u32) -> CopyFile {
        CopyFile { mode, ..CopyFile::new(path, contents) }
    }

    fn skipped(out: &CopyOut) -> Vec<(&str, &str)> {
        out.skipped.iter().map(|s| (s.path.as_str(), s.reason.as_str())).collect()
    }

    #[test]
    fn copy_out_returns_what_copy_in_wrote_and_what_the_program_wrote() {
        let fake = FakeRuntime::new();
        now(fake.create(&ContainerSpec::new("job-1", "alpine:3"))).unwrap();
        now(fake.copy_in("job-1", &[CopyFile::new("/in/config.json", "{}")])).unwrap();
        let out = now(fake.copy_out("job-1", "/in", ROOMY)).unwrap();
        assert_eq!(out, CopyOut::new(vec![CopyFile::new("/in/config.json", "{}")], Vec::new()), "from a created one");

        now(fake.start("job-1")).unwrap();
        fake.put_file("job-1", with_mode("/out/./sub/b", "bee", 0o755));
        fake.put_file("job-1", CopyFile::new("/out/a", "ay"));
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        let out = now(fake.copy_out("job-1", "/out/", ROOMY)).unwrap();
        assert_eq!(out.files, [CopyFile::new("/out/a", "ay"), with_mode("/out/sub/b", "bee", 0o755)]);
        assert!(out.skipped.is_empty());
        let one = now(fake.copy_out("job-1", "/out/sub/b", ROOMY)).unwrap();
        assert_eq!(one.files, [with_mode("/out/sub/b", "bee", 0o755)], "one file by its path");
    }

    #[test]
    fn copy_out_walks_a_folder_part_by_part() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        for path in ["/out/a-b", "/out/a/c", "/out/b", "/out/a/b/d", "/outer/x", "/ou"] {
            fake.put_file("job-1", CopyFile::new(path, "x"));
        }
        let out = now(fake.copy_out("job-1", "/out", ROOMY)).unwrap();
        let paths: Vec<&str> = out.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["/out/a/b/d", "/out/a/c", "/out/a-b", "/out/b"]);
    }

    /// The parents of files and the folders `make_dirs` made count 512 bytes each, as in Docker's archive.
    #[test]
    fn copy_out_counts_the_folders_below_the_path() {
        let fake = FakeRuntime::new();
        now(fake.create(&ContainerSpec::new("job-1", "alpine:3"))).unwrap();
        now(fake.make_dirs("job-1", &[CopyDir::new("/out/z/made"), CopyDir::new("/other")])).unwrap();
        fake.put_file("job-1", CopyFile::new("/out/a/b/c", "x"));
        let read = |bytes| now(fake.copy_out("job-1", "/out", CopyLimits::new(10, 100).with_max_read(bytes))).unwrap();
        let out = read(4 * 512 + 1);
        assert_eq!((out.files.len(), skipped(&out)), (1, vec![]), "a, a/b, z and z/made");
        let out = read(4 * 512);
        assert_eq!(out.files.len(), 1, "read before the folders of z");
        assert_eq!(skipped(&out), [("/out", "the rest was not read: over the read limit of 2048 bytes")]);
    }

    #[test]
    fn copy_out_skips_a_file_over_the_bytes_left_and_stops_at_the_file_limit() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        for (path, size) in [("/out/a", 10), ("/out/b", 5000), ("/out/c", 20)] {
            fake.put_file("job-1", CopyFile::new(path, vec![b'x'; size]));
        }
        let roomy_read = |limits: CopyLimits| limits.with_max_read(1 << 20);
        let out = now(fake.copy_out("job-1", "/out", roomy_read(CopyLimits::new(10, 100)))).unwrap();
        assert_eq!(out.files.iter().map(|f| f.contents.len()).collect::<Vec<_>>(), [10, 20]);
        assert_eq!(skipped(&out), [("/out/b", "5000 bytes, more than the 90 left")]);

        let out = now(fake.copy_out("job-1", "/out", roomy_read(CopyLimits::new(2, 100)))).unwrap();
        assert_eq!(out.files.len(), 1);
        assert_eq!(
            skipped(&out),
            [("/out/b", "5000 bytes, more than the 90 left"), ("/out", "more than 2 files; the rest was not read")]
        );
        let out = now(fake.copy_out("job-1", "/out", roomy_read(CopyLimits::new(3, 100)))).unwrap();
        assert_eq!((out.files.len(), out.skipped.len()), (2, 1), "exactly at the limit: no last entry");
    }

    #[test]
    fn copy_out_stops_in_a_file_over_the_read_limit() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        for (path, size) in [("/out/a", 10), ("/out/b", 500), ("/out/c", 20)] {
            fake.put_file("job-1", CopyFile::new(path, vec![b'x'; size]));
        }
        let out = now(fake.copy_out("job-1", "/out", CopyLimits::new(10, 100))).unwrap();
        assert_eq!(out.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["/out/a"]);
        assert_eq!(skipped(&out), [("/out", "the rest was not read: over the read limit of 400 bytes")]);

        let out = now(fake.copy_out("job-1", "/out", CopyLimits::new(10, 100).with_max_read(510))).unwrap();
        assert_eq!(out.files.len(), 1, "/out/c is past the read limit");
        assert_eq!(skipped(&out).last(), Some(&("/out", "the rest was not read: over the read limit of 510 bytes")));
    }

    #[test]
    fn copy_out_of_what_is_not_there() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.put_file("job-1", CopyFile::new("/out/a", "x"));
        assert_eq!(now(fake.copy_out("job-1", "/missing", ROOMY)).unwrap(), CopyOut::default());
        assert_eq!(now(fake.copy_out("job-1", "/out/a/b", ROOMY)).unwrap(), CopyOut::default(), "below a file");
        assert_eq!(kind(now(fake.copy_out("gone", "/out", ROOMY))), ErrorKind::Conflict);
        for bad in ["out", "/", "/out/../etc"] {
            assert_eq!(kind(now(fake.copy_out("job-1", bad, ROOMY))), ErrorKind::InvalidSpec, "{bad}");
        }
        for zero in [CopyLimits::new(0, 100), CopyLimits::new(10, 0), CopyLimits::new(10, 100).with_max_read(0)] {
            assert_eq!(kind(now(fake.copy_out("job-1", "/out", zero))), ErrorKind::InvalidSpec, "{zero:?}");
            assert_eq!(kind(now(fake.copy_out("gone", "/out", zero))), ErrorKind::InvalidSpec, "before the lookup");
        }
    }

    #[test]
    fn a_tmpfs_is_empty_once_the_container_ended() {
        let fake = FakeRuntime::new();
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.tmpfs.push(Tmpfs::new("/scratch"));
        spec.mounts.push(Mount::new(MountKind::Volume, "keep", "/scratch/keep"));
        now(fake.create(&spec)).unwrap();
        now(fake.start("job-1")).unwrap();
        fake.put_file("job-1", CopyFile::new("/scratch/a", "x"));
        fake.put_file("job-1", CopyFile::new("/scratch/keep/b", "y"));
        let running = now(fake.copy_out("job-1", "/scratch", ROOMY)).unwrap();
        assert_eq!(running.files.len(), 2, "while it runs");
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        let ended = now(fake.copy_out("job-1", "/scratch", ROOMY)).unwrap();
        assert_eq!(ended.files, [CopyFile::new("/scratch/keep/b", "y")], "a volume below the tmpfs stays");
        assert_eq!(now(fake.copy_out("job-1", "/scratch/a", ROOMY)).unwrap(), CopyOut::default());
    }

    #[test]
    fn a_scripted_failure_of_copy_out_is_recorded() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.put_file("job-1", CopyFile::new("/out/a", "x"));
        fake.fail_next(Method::CopyOut, ErrorKind::DaemonUnavailable);
        assert_eq!(kind(now(fake.copy_out("job-1", "/out", ROOMY))), ErrorKind::DaemonUnavailable);
        assert_eq!(now(fake.copy_out("job-1", "/out", ROOMY)).unwrap().files.len(), 1);
        let call = Call::CopyOut { name: "job-1".into(), path: "/out".into(), limits: ROOMY };
        assert_eq!(fake.calls().iter().filter(|c| **c == call).count(), 2);
    }

    #[test]
    #[should_panic(expected = "put_file: no container")]
    fn put_file_panics_for_a_missing_container() {
        FakeRuntime::new().put_file("gone", CopyFile::new("/out/a", "x"));
    }

    #[test]
    fn a_repeated_ensure_keeps_one_network_and_volume() {
        let fake = FakeRuntime::new();
        let mut network = NetworkSpec::new("net");
        network.internal = true;
        network.isolated = true;
        now(fake.ensure_network(&network)).unwrap();
        now(fake.ensure_network(&network)).unwrap();
        now(fake.ensure_volume(&VolumeSpec::new("vol"))).unwrap();
        now(fake.ensure_volume(&VolumeSpec::new("vol"))).unwrap();
        let state = fake.lock();
        assert_eq!((state.networks.len(), state.volumes.len()), (1, 1));
        assert_eq!(state.networks["net"], network);
    }

    #[test]
    fn isolation_requires_an_internal_network() {
        let fake = FakeRuntime::new();
        let mut network = NetworkSpec::new("net");
        assert!(!network.isolated);
        network.isolated = true;
        assert_eq!(kind(now(fake.ensure_network(&network))), ErrorKind::InvalidSpec);
        assert!(fake.lock().networks.is_empty());
        assert_eq!(fake.calls(), [Call::EnsureNetwork(network)]);
    }

    #[test]
    fn a_bad_sysctl_fails_the_create_before_anything_is_made_and_is_recorded() {
        let fake = FakeRuntime::new();
        for name in ["vm.swappiness", "net.ipv4 .ip_forward"] {
            let mut spec = ContainerSpec::new("job-1", "alpine:3");
            spec.sysctls.insert(name.into(), "10".into());
            assert_eq!(kind(now(fake.create(&spec))), ErrorKind::InvalidSpec, "{name}");
            assert_eq!(fake.calls().last(), Some(&Call::Create(Box::new(spec))));
        }
        assert!(fake.lock().containers.is_empty());
    }

    #[test]
    fn a_bad_ulimit_fails_the_create_before_anything_is_made_and_is_recorded() {
        let fake = FakeRuntime::new();
        for (name, soft, hard) in [("cores", 0, 0), ("nofile", 4096, 1024), ("core", -2, -2)] {
            let mut spec = ContainerSpec::new("job-1", "alpine:3");
            spec.ulimits.insert(name.into(), Ulimit::new(soft, hard));
            let error = now(fake.create(&spec)).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidSpec, "{name}");
            assert!(error.message.contains(&format!("ulimit {name:?}")), "{error}");
            assert_eq!(fake.calls().last(), Some(&Call::Create(Box::new(spec))));
        }
        assert!(fake.lock().containers.is_empty());
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.ulimits.insert("core".into(), Ulimit::new(0, 0));
        now(fake.create(&spec)).unwrap();
        assert_eq!(fake.lock().containers["job-1"].spec, spec, "a valid ulimit is kept with the spec");
    }

    #[test]
    fn the_fake_refuses_a_malformed_runtime_and_keeps_a_valid_one() {
        let fake = FakeRuntime::new();
        for name in ["run sc", "runsc.v1"] {
            let mut spec = ContainerSpec::new("job-1", "alpine:3");
            spec.runtime = Some(name.into());
            let error = now(fake.create(&spec)).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidSpec, "{name}");
            assert!(error.message.contains(&format!("runtime {name:?}")), "{error}");
            assert_eq!(fake.calls().last(), Some(&Call::Create(Box::new(spec))));
        }
        assert!(fake.lock().containers.is_empty());
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.runtime = Some("runsc".into());
        now(fake.create(&spec)).unwrap();
        assert_eq!(fake.lock().containers["job-1"].spec.runtime.as_deref(), Some("runsc"), "kept with the spec");
    }

    #[test]
    fn the_fake_keeps_the_sysctls_and_pull_policy_and_models_no_images() {
        let fake = FakeRuntime::new();
        let mut spec = ContainerSpec::new("job-1", "factory/proxy:dev");
        spec.pull = PullPolicy::Never;
        spec.sysctls.insert("net.ipv4.ip_forward".into(), "0".into());
        spec.sysctls.insert("net.ipv4.ip_local_port_range".into(), "40000 50000".into());
        now(fake.create(&spec)).unwrap();
        let mut always = spec.clone();
        always.pull = PullPolicy::Always;
        now(fake.create(&always)).unwrap();
        assert_eq!(fake.lock().containers["job-1"].spec, spec, "a repeat keeps the first spec");
        assert_eq!(fake.calls(), [Call::Create(Box::new(spec)), Call::Create(Box::new(always))]);
    }

    #[test]
    fn an_existing_network_with_another_internal_flag_conflicts() {
        let fake = FakeRuntime::new();
        let mut internal = NetworkSpec::new("net");
        internal.internal = true;
        now(fake.ensure_network(&internal)).unwrap();
        let mut labelled = NetworkSpec::new("net");
        labelled.internal = true;
        labelled.labels.insert("other".into(), "label".into());
        now(fake.ensure_network(&labelled)).unwrap();
        let error = now(fake.ensure_network(&NetworkSpec::new("net"))).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Conflict);
        assert!(error.message.contains("internal = true"), "{error}");
        assert!(fake.lock().networks["net"].internal);
    }

    #[test]
    fn an_existing_network_with_another_isolated_flag_conflicts() {
        for isolated in [false, true] {
            let fake = FakeRuntime::new();
            let mut network = NetworkSpec::new("net");
            network.internal = true;
            network.isolated = isolated;
            now(fake.ensure_network(&network)).unwrap();
            let mut different = network.clone();
            different.isolated = !isolated;
            let error = now(fake.ensure_network(&different)).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Conflict);
            assert!(error.message.contains(&format!("isolated = {isolated}")), "{error}");
            assert_eq!(fake.lock().networks["net"], network);
        }
    }

    /// Scenarios: A network in use, and A free network.
    #[test]
    fn remove_network_keeps_a_network_a_running_container_uses() {
        let fake = FakeRuntime::new();
        now(fake.ensure_network(&NetworkSpec::new("n"))).unwrap();
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.network = Networking::Attach(vec![NetworkAttachment::new("n")]);
        now(fake.create(&spec)).unwrap();
        now(fake.start("job-1")).unwrap();
        assert_eq!(now(fake.remove_network("n")).unwrap(), NetworkRemoval::InUse);
        assert!(fake.lock().networks.contains_key("n"));
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        assert_eq!(now(fake.remove_network("n")).unwrap(), NetworkRemoval::Removed, "an exited container keeps none");
        assert_eq!(now(fake.remove_network("n")).unwrap(), NetworkRemoval::Absent);
        assert!(fake.lock().networks.is_empty());
    }

    #[test]
    fn remove_network_removes_only_the_exact_name_and_fails_as_scripted() {
        let fake = FakeRuntime::new();
        now(fake.ensure_network(&NetworkSpec::new("net-r1"))).unwrap();
        let mut created = ContainerSpec::new("job-1", "alpine:3");
        created.network = Networking::Attach(vec![NetworkAttachment::new("net-r1")]);
        now(fake.create(&created)).unwrap();
        assert_eq!(now(fake.remove_network("net-r")).unwrap(), NetworkRemoval::Absent, "only the exact name");
        fake.fail_next(Method::RemoveNetwork, ErrorKind::DaemonUnavailable);
        assert_eq!(kind(now(fake.remove_network("net-r1"))), ErrorKind::DaemonUnavailable);
        assert!(fake.lock().networks.contains_key("net-r1"), "a failure has no effect");
        assert_eq!(now(fake.remove_network("net-r1")).unwrap(), NetworkRemoval::Removed, "a created one keeps none");
        let removals = fake.calls().into_iter().filter(|call| matches!(call, Call::RemoveNetwork(_))).count();
        assert_eq!(removals, 3, "failed calls are recorded too");
    }

    #[test]
    fn a_sweep_removes_by_label() {
        let fake = FakeRuntime::new();
        for run in ["r1", "r2"] {
            let mut network = NetworkSpec::new(format!("net-{run}"));
            network.labels.insert("run".into(), run.into());
            now(fake.ensure_network(&network)).unwrap();
            let mut volume = VolumeSpec::new(format!("vol-{run}"));
            volume.labels.insert("run".into(), run.into());
            now(fake.ensure_volume(&volume)).unwrap();
            let mut spec = labelled(&format!("job-{run}"), run);
            spec.network = Networking::Attach(vec![NetworkAttachment::new(format!("net-{run}"))]);
            spec.mounts.push(Mount::new(MountKind::Volume, format!("vol-{run}"), "/work"));
            now(fake.create(&spec)).unwrap();
            now(fake.start(&format!("job-{run}"))).unwrap();
        }
        let swept = now(fake.sweep(&Label::new("run", "r1"))).unwrap();
        assert_eq!(swept.containers, ["job-r1"]);
        assert_eq!(swept.networks, ["net-r1"]);
        assert_eq!(swept.volumes, ["vol-r1"]);
        assert!(swept.skipped.is_empty());
        let state = fake.lock();
        assert_eq!(state.containers.keys().collect::<Vec<_>>(), ["job-r2"]);
        assert_eq!(state.networks.keys().collect::<Vec<_>>(), ["net-r2"]);
        assert_eq!(state.volumes.keys().collect::<Vec<_>>(), ["vol-r2"]);
        drop(state);
        assert_eq!(now(fake.sweep(&Label::new("run", "r1"))).unwrap(), Swept::default(), "nothing left");
    }

    #[test]
    fn a_sweep_skips_a_network_and_a_volume_in_use() {
        let fake = FakeRuntime::new();
        let mut network = NetworkSpec::new("net-r1");
        network.labels.insert("run".into(), "r1".into());
        now(fake.ensure_network(&network)).unwrap();
        let mut volume = VolumeSpec::new("vol-r1");
        volume.labels.insert("run".into(), "r1".into());
        now(fake.ensure_volume(&volume)).unwrap();
        let mut other = ContainerSpec::new("other", "alpine:3");
        other.network = Networking::Attach(vec![NetworkAttachment::new("net-r1")]);
        other.mounts.push(Mount::new(MountKind::Volume, "vol-r1", "/data"));
        now(fake.create(&other)).unwrap();

        let swept = now(fake.sweep(&Label::new("run", "r1"))).unwrap();
        assert!(swept.networks.is_empty() && swept.volumes.is_empty());
        assert_eq!(
            swept.skipped,
            [
                Skipped::new(Resource::Network, "net-r1", "in use by other"),
                Skipped::new(Resource::Volume, "vol-r1", "in use by other"),
            ]
        );
        let state = fake.lock();
        assert!(state.networks.contains_key("net-r1") && state.volumes.contains_key("vol-r1"));
    }

    #[test]
    fn scripted_exit() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.exit_with("job-1", ContainerStatus::Exited { code: 3 });
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Exited { code: 3 });
        let methods: Vec<Method> = fake.calls().iter().map(Call::method).collect();
        assert_eq!(methods, [Method::Create, Method::Start, Method::Inspect]);
    }

    #[test]
    fn scripted_failure() {
        let fake = FakeRuntime::new();
        let spec = ContainerSpec::new("job-1", "alpine:3");
        fake.fail_next(Method::Create, ErrorKind::DaemonUnavailable);
        let error = now(fake.create(&spec)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::DaemonUnavailable);
        assert!(error.is_retryable());
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Missing);
        now(fake.create(&spec)).unwrap();
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Created);
    }

    #[test]
    fn a_failure_lasts_until_it_is_cleared_and_has_no_effect() {
        let fake = FakeRuntime::new();
        started(&fake, "job-1");
        fake.fail_always(Method::Stop, ErrorKind::Other);
        for _ in 0..2 {
            assert_eq!(kind(now(fake.stop("job-1", Duration::ZERO))), ErrorKind::Other);
            assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Running);
        }
        fake.clear_failures();
        now(fake.stop("job-1", Duration::ZERO)).unwrap();
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Exited { code: 143 });
        assert_eq!(fake.calls().iter().filter(|call| call.method() == Method::Stop).count(), 3, "failed ones too");
    }

    #[test]
    fn clones_share_their_state() {
        let fake = FakeRuntime::new();
        let clone = fake.clone();
        started(&clone, "job-1");
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Running);
        assert_eq!(fake.calls(), clone.calls());
    }

    /// A container made with `secret_files` and a tmpfs at `/run/secrets`.
    fn with_secrets(fake: &FakeRuntime, name: &str) {
        let mut spec = ContainerSpec::new(name, "alpine:3");
        spec.secret_files = true;
        spec.read_only_root = true;
        spec.user = Some("1000:1000".into());
        spec.tmpfs.push(Tmpfs { uid: Some(1000), mode: Some(0o700), ..Tmpfs::new("/run/secrets") });
        now(fake.create(&spec)).unwrap();
    }

    fn secret(path: &str, contents: &str, mode: u32) -> CopyFile {
        CopyFile { mode, ..CopyFile::new(path, contents) }
    }

    /// Scenario: Files on a tmpfs.
    #[test]
    fn start_with_files_runs_the_container_with_its_files_on_a_tmpfs() {
        let fake = FakeRuntime::new();
        with_secrets(&fake, "job-1");
        let files = [secret("/run/secrets/./key", "s3cret", 0o400), secret("/run/secrets/token", "t0ken", 0o440)];
        now(fake.start_with_files("job-1", &files)).unwrap();
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Running);
        assert_eq!(
            fake.secret_files("job-1"),
            [secret("/run/secrets/key", "s3cret", 0o400), secret("/run/secrets/token", "t0ken", 0o440)]
        );
    }

    /// Scenario: Started without files.
    #[test]
    fn start_of_a_container_with_secret_files_runs_it_without_any() {
        let fake = FakeRuntime::new();
        with_secrets(&fake, "job-1");
        now(fake.start("job-1")).unwrap();
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Running);
        assert!(fake.secret_files("job-1").is_empty());
        with_secrets(&fake, "job-2");
        now(fake.start_with_files("job-2", &[])).unwrap();
        assert_eq!(now(fake.inspect("job-2")).unwrap(), ContainerStatus::Running);
    }

    /// Scenario: Files for a running container.
    #[test]
    fn a_started_container_gets_no_secret_files_and_none_is_checked() {
        let fake = FakeRuntime::new();
        with_secrets(&fake, "job-1");
        now(fake.start("job-1")).unwrap();
        let outside = [secret("/etc/key", "x", 0o400)];
        now(fake.start_with_files("job-1", &outside)).unwrap();
        assert!(fake.secret_files("job-1").is_empty());
        fake.exit_with("job-1", ContainerStatus::Exited { code: 0 });
        now(fake.start_with_files("job-1", &outside)).unwrap();
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Exited { code: 0 });
        assert_eq!(kind(now(fake.start_with_files("gone", &outside))), ErrorKind::Conflict);
    }

    /// Scenarios: A file outside a tmpfs; Files without the flag.
    #[test]
    fn a_refused_secret_file_starts_nothing() {
        let fake = FakeRuntime::new();
        with_secrets(&fake, "job-1");
        let files = [secret("/run/secrets/key", "x", 0o400), secret("/etc/key", "x", 0o400)];
        assert_eq!(kind(now(fake.start_with_files("job-1", &files))), ErrorKind::InvalidSpec);
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Created);
        assert!(fake.secret_files("job-1").is_empty());

        let mut spec = ContainerSpec::new("plain", "alpine:3");
        spec.tmpfs.push(Tmpfs::new("/run/secrets"));
        now(fake.create(&spec)).unwrap();
        let error = now(fake.start_with_files("plain", &files[..1])).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidSpec);
        assert_eq!(error.message, "start plain: the container was made without secret_files");
        assert_eq!(now(fake.inspect("plain")).unwrap(), ContainerStatus::Created);
        now(fake.start_with_files("plain", &[])).unwrap();
        assert_eq!(now(fake.inspect("plain")).unwrap(), ContainerStatus::Running, "no files: a plain start");
    }

    /// Scenario: The fake's call log.
    #[test]
    fn the_call_log_names_paths_and_lengths_only() {
        let fake = FakeRuntime::new();
        with_secrets(&fake, "job-1");
        fake.fail_next(Method::StartWithFiles, ErrorKind::DaemonUnavailable);
        let files = [secret("/run/secrets/key", "s3cret", 0o400)];
        assert_eq!(kind(now(fake.start_with_files("job-1", &files))), ErrorKind::DaemonUnavailable);
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Created, "a scripted failure has no effect");
        now(fake.start_with_files("job-1", &files)).unwrap();
        let call = Call::StartWithFiles { name: "job-1".into(), files: vec![("/run/secrets/key".into(), 6)] };
        assert_eq!(fake.calls()[1..], [call.clone(), Call::Inspect("job-1".into()), call]);
        for output in
            [format!("{:?}", fake.calls()), format!("{:#?}", fake), format!("{:?}", fake.secret_files("job-1"))]
        {
            assert!(!output.contains("s3cret"), "{output}");
        }
    }

    /// A host's runtime written before `start_with_files`: only the required methods, forwarded to the fake.
    struct Old(FakeRuntime);

    #[async_trait]
    impl ContainerRuntime for Old {
        async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
            self.0.create(spec).await
        }
        async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
            self.0.copy_in(name, files).await
        }
        async fn start(&self, name: &str) -> Result<(), ContainerError> {
            self.0.start(name).await
        }
        async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
            self.0.inspect(name).await
        }
        async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError> {
            self.0.logs(name, tail_lines).await
        }
        async fn stop(&self, name: &str, grace: Duration) -> Result<(), ContainerError> {
            self.0.stop(name, grace).await
        }
        async fn remove(&self, name: &str) -> Result<(), ContainerError> {
            self.0.remove(name).await
        }
        async fn list(&self, label: &Label) -> Result<Vec<ContainerSummary>, ContainerError> {
            self.0.list(label).await
        }
        async fn ensure_network(&self, spec: &NetworkSpec) -> Result<(), ContainerError> {
            self.0.ensure_network(spec).await
        }
        async fn remove_network(&self, name: &str) -> Result<NetworkRemoval, ContainerError> {
            self.0.remove_network(name).await
        }
        async fn ensure_volume(&self, spec: &VolumeSpec) -> Result<(), ContainerError> {
            self.0.ensure_volume(spec).await
        }
        async fn sweep(&self, label: &Label) -> Result<Swept, ContainerError> {
            self.0.sweep(label).await
        }
    }

    /// Scenario: A runtime written before start_with_files.
    #[test]
    fn a_runtime_without_start_with_files_refuses_files_and_starts_without() {
        let fake = FakeRuntime::new();
        let old = Old(fake.clone());
        with_secrets(&fake, "job-1");
        let error = now(old.start_with_files("job-1", &[secret("/run/secrets/key", "s3cret", 0o400)])).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert!(!error.message.contains("s3cret"), "{error}");
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Created);
        now(old.start_with_files("job-1", &[])).unwrap();
        assert_eq!(fake.calls().last(), Some(&Call::Start("job-1".into())), "the default calls start");
        assert_eq!(now(fake.inspect("job-1")).unwrap(), ContainerStatus::Running);
    }
}
