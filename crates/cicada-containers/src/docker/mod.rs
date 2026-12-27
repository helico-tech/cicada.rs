//! [`DockerRuntime`]: the [`ContainerRuntime`] over the Docker Engine API (feature `docker`).

mod archive;
mod auth;
mod context;
mod map;

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use bollard::container::{AttachContainerResults, LogOutput};
use bollard::errors::Error as DockerError;
use bollard::models::{ContainerInspectResponse, VolumeCreateRequest};
use bollard::query_parameters::{
    AttachContainerOptionsBuilder, ContainerArchiveInfoOptionsBuilder, CreateContainerOptionsBuilder,
    CreateImageOptionsBuilder, DownloadFromContainerOptionsBuilder, EventsOptionsBuilder, InspectContainerOptions,
    InspectNetworkOptions, KillContainerOptions, ListContainersOptionsBuilder, ListNetworksOptionsBuilder,
    ListVolumesOptionsBuilder, LogsOptionsBuilder, RemoveContainerOptionsBuilder, RemoveVolumeOptions,
    StartContainerOptions, StopContainerOptionsBuilder, UploadToContainerOptionsBuilder,
};
use bollard::{ClientVersion, Docker};
use futures::{StreamExt, TryStreamExt};
use tokio::io::AsyncWriteExt;
use tokio::sync::OnceCell;
use tokio::time::Instant;

use self::map::{PullStep, Upload, fail, kind_of, message_of, status_code};
use crate::copy::Collector;
use crate::dirs::{self, MAKE, Stat, ToMake};
use crate::logs::{Counter, Pager, Tail, check_max_lines};
use crate::paths::{MountTarget, secret_paths};
use crate::{
    ContainerError, ContainerRuntime, ContainerSpec, ContainerStatus, ContainerSummary, CopyDir, CopyFile, CopyLimits,
    CopyOut, ErrorKind, FollowedLine, Label, LogCursor, LogFollow, LogLine, LogPage, NetworkInfo, NetworkRemoval,
    NetworkSpec, PREFIX_LABEL, Resource, RuntimeInfo, SECRET_FILES_LOST, Skipped, Swept, VolumeSpec,
};

/// The oldest Docker Engine API the backend speaks: Docker 25, which joins several networks in one create.
const API_FLOOR: ClientVersion = ClientVersion { major_version: 1, minor_version: 44 };

/// How much longer than the grace period a stop may take before the request gives up.
const STOP_SLACK: Duration = Duration::from_secs(60);

/// How long an end that may be out of memory is looked at again before it is told as it is. Docker 29 sets `OOMKilled`
/// up to 15 ms after it says that the container exited; the rest is for a machine under load.
const OOM_WAIT: Duration = Duration::from_secs(1);

/// How long Docker has to tell the starts of a container that it knows of: its stream of events has no limit of its
/// own, and a daemon whose clock is behind ends it late.
const EVENTS_WAIT: Duration = Duration::from_secs(10);

/// The time between two of those looks.
const OOM_POLL: Duration = Duration::from_millis(50);

/// A [`ContainerRuntime`] over the Docker Engine API, by [bollard](https://docs.rs/bollard), without TLS.
///
/// [`new`](Self::new) finds the daemon at its first call, as the `docker` CLI does, in this order: `DOCKER_HOST`; else
/// the CLI context `DOCKER_CONTEXT` names; else the local socket `/var/run/docker.sock` when it exists; else the
/// `currentContext` of the CLI's `config.json`. A context's endpoint must be `unix://`, `tcp://` or `http://` without
/// TLS; other setups use [`connect_to`](Self::connect_to). [`connect`](Self::connect) finds it at once and fails when
/// there is none. It needs Docker 25 or later (API 1.44) and the host's Tokio runtime.
///
/// - Containers are found by their exact name: Docker would also take an ID prefix, so every call inspects first,
///   treats another name as missing and acts on the full ID it found.
/// - [`create`](ContainerRuntime::create) pulls a missing image with the machine's `docker login`, read as the CLI
///   reads it at each pull: `config.json` in the folder set with [`docker_config`](Self::docker_config), else in
///   `DOCKER_CONFIG`, else in `$HOME/.docker`. For the image's registry (Docker Hub when its first part names no host)
///   it takes the helper `credHelpers` names, else the `credsStore` helper, else the `auths` entry. A helper runs as
///   `docker-credential-<name> get` from `PATH` and is killed after 10 s. A missing or broken file, a registry without
///   an entry or a failing helper gives a pull without credentials, so a public image still works. The message of a
///   failed pull ends with where its credentials came from, or why there were none, never with a credential. An
///   existing container is kept, even when its image is gone.
/// - [`list`](ContainerRuntime::list) leaves out a container removed since Docker listed it, and one whose state
///   Docker does not report; [`inspect`](ContainerRuntime::inspect), [`start`](ContainerRuntime::start),
///   [`copy_in`](ContainerRuntime::copy_in) and [`stop`](ContainerRuntime::stop) of such a name fail with `Other`.
/// - Docker says that a container exited a moment before it says that it ran out of memory. So
///   [`inspect`](ContainerRuntime::inspect) and [`list`](ContainerRuntime::list) look again, for at most a second in all,
///   at a container with a memory limit that ended with code 137 in the last 30 seconds by this machine's clock. One
///   that was killed for another reason, as by [`stop`](ContainerRuntime::stop) past its grace period, is told as
///   `Exited` with 137 after that second.
/// - [`stop`](ContainerRuntime::stop) sends the image's stop signal, as `docker stop` does: SIGTERM (exit code 143)
///   unless the image names another, such as SIGINT (130) for `postgres`.
/// - [`copy_in`](ContainerRuntime::copy_in) writes with a read-only root only below a volume or bind mount. It never
///   writes at or below a tmpfs, which Docker mounts only at start, over the file, and never onto a mount target.
/// - A container made with [`secret_files`](ContainerSpec::secret_files) has stdin open once and an entrypoint that
///   runs a fixed `/bin/sh` script before the command Docker would otherwise run (the spec's or the image's entrypoint,
///   then the spec's command, or the image's when the spec sets no entrypoint); a spec and image with nothing to run
///   fail `create` with `InvalidSpec`. [`start_with_files`](ContainerRuntime::start_with_files) attaches to stdin,
///   starts the container and writes each file's mode, length and path, its bytes, and an end line, then closes its
///   side of stdin and returns, without waiting for the attach to end. The script writes each file onto the tmpfs with
///   its mode, then runs the command in its place, with stdin at its end. If stdin ends before the end line, as when
///   the host dies between start and write, or a file cannot be written, the container exits 1 with a message that
///   starts with `cicada:` on stderr, before its command runs; its logs tell that from the command's own exit 1. The
///   contents travel only over the attach stream: never in the container's config, command line, logs or a layer.
/// - When stdin ended before the end line, [`inspect`](ContainerRuntime::inspect) reports `Failed` with the reason
///   [`SECRET_FILES_LOST`], and [`create`](ContainerRuntime::create) makes the container again. The proof is its whole
///   log, written since its last start: the script prints a random text from its own command line, which is gone once
///   the command runs. There is no proof, and the end stays `Exited` with code 1, with [`init`](ContainerSpec::init),
///   whose process keeps that command line for the command to read, with a log driver that cannot be read, and for a
///   container that a version before 0.43.0 made. [`list`](ContainerRuntime::list) reads no log and tells every such
///   end as `Exited`. A container with secret files and without `init` has no init process, also when the daemon gives
///   one by default.
/// - Docker gives a start up when its caller goes away, as a node that is killed. The container then never ran, and
///   [`inspect`](ContainerRuntime::inspect) reports `Created`, so the next start runs it. Any other error of a start is
///   `Failed`.
/// - Docker starts a container that has ended again. When another caller started one with secret files since the look
///   at its state, and it ended, the late start kills it (code 137) before it gets its files, so its command does not
///   run.
/// - [`make_dirs`](ContainerRuntime::make_dirs) asks Docker's archive stat for each part of a named folder from the
///   root, follows links itself, and uploads a tar of only the missing folders under their paths without links, owned
///   by uid and gid 0, so no existing folder's owner or mode changes. Docker's stat answers a link with its target
///   already resolved, so a chain of links counts as one; a link loop makes the stat fail, and the call with `Other`.
/// - [`logs_since`](ContainerRuntime::logs_since) reads Docker's log with timestamps from the cursor's second and
///   stops once the page is full. [`logs`](ContainerRuntime::logs) and `logs_since` of a container whose log driver
///   cannot be read (`none`; Docker's 501) fail with `Unsupported`.
/// - [`logs_tail`](ContainerRuntime::logs_tail) reads Docker's own tail with timestamps, and then the log from the
///   first second of that tail on, as its cursors count the lines of that second: two reads, however long the log is.
/// - [`follow_logs`](ContainerRuntime::follow_logs) reads Docker's log with follow and timestamps from the cursor's
///   second, skipping the lines the cursor counts as `logs_since` does, on a client without bollard's request timeout
///   (120 s, which covers the wait for Docker's answer), so a quiet container keeps its follow. Docker ends the read
///   after the last line of a container that is not running, also one removed during the follow; a container removed
///   before the read starts ends it too. Docker's 501 is `Unsupported`.
/// - [`info`](ContainerRuntime::info) asks `GET /version` and gives its `Arch` and `Os` as they are, with bollard's
///   request timeout (120 s) and no limit of its own.
/// - [`inspect_network`](ContainerRuntime::inspect_network) asks Docker's network inspect, keeps only a network named
///   exactly as asked, and reports `isolated` as `false` below API 1.48 (Docker 28).
/// - [`copy_out`](ContainerRuntime::copy_out) reads Docker's archive of the path as a stream, on a blocking thread of
///   the host's Tokio runtime, and holds only the kept files. An error during the stream fails the whole call.
/// - Secret environment goes to Docker only in the body of the create call, and an error message never holds a secret
///   value. The backend logs nothing; bollard logs request bodies at `debug` under the target `bollard`, so keep that
///   target at `info` or above.
pub struct DockerRuntime {
    /// The client of a daemon found by a constructor; `None` with [`new`](Self::new), where the first call finds it.
    client: Option<Docker>,
    negotiated: OnceCell<Docker>,
    docker_config: Option<PathBuf>,
}

impl fmt::Debug for DockerRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DockerRuntime").field("negotiated", &self.negotiated.initialized()).finish_non_exhaustive()
    }
}

impl Default for DockerRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl DockerRuntime {
    /// A runtime that finds its daemon at its first call, in the order of [`connect`](Self::connect). It never fails,
    /// so a host builds it in `main` and every command of its binary works without Docker.
    ///
    /// What `connect` refuses, such as a socket that does not exist, is the error of the call instead, and the next
    /// call looks again: a Docker started later is found. Once a call reached a daemon, the runtime stays with it. The
    /// container actor counts these errors and backs off, as for any runtime error.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use cicada_containers::{ContainerRuntime, DockerRuntime};
    ///
    /// let runtime: Arc<dyn ContainerRuntime> = Arc::new(DockerRuntime::new()); // no `?`, also while Docker is stopped
    /// ```
    pub fn new() -> Self {
        Self { client: None, negotiated: OnceCell::new(), docker_config: None }
    }

    /// A runtime for the daemon the `docker` CLI would use, for a host that must not start without one; any other uses
    /// [`new`](Self::new). The daemon is found in this order:
    ///
    /// 1. `DOCKER_HOST`, when it is set.
    /// 2. The context `DOCKER_CONTEXT` names, when it is set and not empty, even when the local socket exists; the
    ///    context `default` is the local socket.
    /// 3. The local socket `/var/run/docker.sock`, when it exists.
    /// 4. The `currentContext` of `config.json` in `DOCKER_CONFIG`, else in `$HOME/.docker`; none, `default` or a
    ///    missing `config.json` is the local socket.
    ///
    /// A context's endpoint is `Endpoints.docker.Host` of `contexts/meta/<sha256 of its name>/meta.json` in that
    /// folder ([`docker_config`](Self::docker_config) does not apply: it is set after `connect`).
    ///
    /// It does not contact the daemon: the API version is agreed on the first call, so a host starts while the daemon
    /// is down and its calls fail with the retryable `DaemonUnavailable` until it is up. Fails with
    /// `DaemonUnavailable` when the socket file does not exist, naming the context and its endpoint for a context's.
    /// Fails with `Other` for a `DOCKER_HOST` scheme it does not support (`https`, `ssh`), and, naming the context and
    /// where its name came from, for a context it cannot read (no meta file, no docker endpoint, broken JSON, no config
    /// folder) or use: one with TLS (`SkipTLSVerify`, or TLS files under `contexts/tls`) or a scheme other than
    /// `unix`, `tcp` and `http`. It never falls back to the local socket then; set `DOCKER_HOST` or use
    /// [`connect_to`](Self::connect_to).
    pub fn connect() -> Result<Self, ContainerError> {
        Self::find_daemon().map(Self::with_client)
    }

    /// The client of the daemon [`connect`](Self::connect) describes, not yet contacted.
    fn find_daemon() -> Result<Docker, ContainerError> {
        let docker_context = std::env::var("DOCKER_CONTEXT").ok();
        let config_dir = auth::config_dir(None);
        Self::client_from(&context::Inputs {
            docker_host: std::env::var("DOCKER_HOST").is_ok(),
            docker_context: docker_context.as_deref(),
            config_dir: config_dir.as_deref(),
            socket_exists: Path::new(context::LOCAL_SOCKET).exists(),
        })
    }

    /// [`find_daemon`](Self::find_daemon) with what it reads from the process given as values.
    fn client_from(inputs: &context::Inputs<'_>) -> Result<Docker, ContainerError> {
        match context::resolve(inputs)? {
            context::Endpoint::Defaults => {
                Docker::connect_with_defaults().map_err(|e| fail("connect to", "docker", &e))
            }
            context::Endpoint::Context(context) => {
                Self::client_of(&context.host, &format!("{} of {context}", context.host))
            }
        }
    }

    /// A runtime for the daemon at `host`, read as `DOCKER_HOST` would be: `unix:///path/docker.sock`,
    /// `tcp://host:port` or `http://host:port`. For a host that finds its daemon in a way [`connect`](Self::connect)
    /// does not, such as a TLS or `ssh` context; otherwise as `connect`, which it does not change.
    pub fn connect_to(host: &str) -> Result<Self, ContainerError> {
        Self::client_of(host, host).map(Self::with_client)
    }

    /// The client of the daemon at `host`, whose errors name `label`.
    fn client_of(host: &str, label: &str) -> Result<Docker, ContainerError> {
        Docker::connect_with_host(host).map_err(|e| fail("connect to", label, &e))
    }

    fn with_client(client: Docker) -> Self {
        Self { client: Some(client), ..Self::new() }
    }

    /// Reads Docker's `config.json` for a pull from `dir` instead of `DOCKER_CONFIG` or `$HOME/.docker`: for a host
    /// that runs as a service whose home is not the user's, or a test with its own login.
    pub fn docker_config(mut self, dir: impl Into<PathBuf>) -> Self {
        self.docker_config = Some(dir.into());
        self
    }

    /// The client at the agreed API version, of the daemon found now when no constructor did; a failure is not kept, so
    /// the next call tries again.
    async fn docker(&self) -> Result<&Docker, ContainerError> {
        self.negotiated
            .get_or_try_init(|| async {
                let client = self.client.clone().map_or_else(Self::find_daemon, Ok)?;
                let docker = client.negotiate_version().await.map_err(|e| fail("connect to", "docker", &e))?;
                let version = docker.client_version();
                if version < API_FLOOR {
                    return Err(ContainerError::new(
                        ErrorKind::Other,
                        format!("connect to docker: API {version} is older than {API_FLOOR} (Docker 25)"),
                    ));
                }
                Ok(docker)
            })
            .await
    }

    /// The container whose name is exactly `name`, with its full ID; `None` when there is none.
    async fn find(&self, docker: &Docker, name: &str) -> Result<Option<Found>, ContainerError> {
        match docker.inspect_container(name, None::<InspectContainerOptions>).await {
            Ok(info) if info.name.as_deref().and_then(|n| n.strip_prefix('/')) == Some(name) => {
                Ok(info.id.clone().map(|id| Found { id, info }))
            }
            Ok(_) => Ok(None),
            Err(e) if status_code(&e) == Some(404) => Ok(None),
            Err(e) => Err(fail("inspect", name, &e)),
        }
    }

    /// The status of the found container, or `Other` for a state Docker did not report.
    fn status(name: &str, found: &Found) -> Result<ContainerStatus, ContainerError> {
        found
            .info
            .state
            .as_ref()
            .and_then(map::status_of)
            .ok_or_else(|| ContainerError::new(ErrorKind::Other, format!("inspect {name}: Docker reports no state")))
    }

    /// Whether the command of the found container never ran because its secret files never arrived, shown by its whole
    /// log ([`map::never_ran`]) and one start. Whatever else the log holds, and a log that Docker cannot read, is no,
    /// and so is a doubt about the starts ([`started_once`](Self::started_once)). Only a daemon that does not answer
    /// the read of the log is an error, as a later try can say more.
    async fn lost_secret_files(docker: &Docker, name: &str, found: &Found) -> Result<bool, ContainerError> {
        let Some(map::NeverRan { lines, started, finished }) = map::never_ran_log(&found.info) else {
            return Ok(false);
        };
        let options = LogsOptionsBuilder::new().follow(false).stdout(true).stderr(true).timestamps(true).build();
        let mut stream = docker.logs(&found.id, Some(options));
        let mut log = Vec::new();
        while let Some(frame) = stream.next().await {
            match frame.map(|frame| map::log_line(name, frame)) {
                Ok(Ok(line)) => log.push(line),
                Err(e) if kind_of(&e) == ErrorKind::DaemonUnavailable => return Err(map::log_read_failed(name, &e)),
                Ok(Err(_)) | Err(_) => return Ok(false),
            }
            if log.len() > lines.len() {
                return Ok(false);
            }
        }
        Ok(map::never_ran(&log, &lines, started) && Self::started_once(docker, &found.id, finished).await)
    }

    /// Whether Docker knows of no second start of the container `id`, which ended at the instant `finished`: the log of
    /// its last start says nothing about the others. An error, and no whole answer within [`EVENTS_WAIT`], is a doubt
    /// and so no. Docker keeps its last 256 events, and none over a restart of the daemon: it cannot tell of a start
    /// that it forgot.
    async fn started_once(docker: &Docker, id: &str, finished: SystemTime) -> bool {
        // Docker sends the event of a start a moment after it, which can be after the end of a short run.
        let until = finished.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default() + Duration::from_secs(1);
        let filters = HashMap::from([("container", vec![id]), ("event", vec!["start"])]);
        let options = EventsOptionsBuilder::new().since("1").until(&until.as_secs_f64().to_string()).filters(&filters);
        let starts = docker.events(Some(options.build())).try_fold(0, |starts, _| std::future::ready(Ok(starts + 1)));
        matches!(tokio::time::timeout(EVENTS_WAIT, starts).await, Ok(Ok(..=1)))
    }

    /// Inspects again each of `unsure`, whose ends may be out of memory ([`map::may_be_out_of_memory`]), until Docker
    /// says so of each or [`OOM_WAIT`] is over: one wait for all. One that is gone keeps the end it had. A failed look is
    /// an error, as a caller stores the end it is told.
    async fn look_again(docker: &Docker, mut unsure: Vec<&mut ContainerInspectResponse>) -> Result<(), ContainerError> {
        let until = Instant::now() + OOM_WAIT;
        while !unsure.is_empty() && Instant::now() < until {
            tokio::time::sleep(OOM_POLL).await;
            let mut still = Vec::new();
            for info in unsure {
                let Some(id) = info.id.as_deref() else { continue };
                match docker.inspect_container(id, None::<InspectContainerOptions>).await {
                    Ok(next) => *info = next,
                    Err(e) if status_code(&e) == Some(404) => continue,
                    Err(e) => return Err(fail("inspect", id, &e)),
                }
                if map::may_be_out_of_memory(info, SystemTime::now()) {
                    still.push(info);
                }
            }
            unsure = still;
        }
        Ok(())
    }

    /// Gets the image of `spec` onto the machine as its [`pull`](ContainerSpec::pull) policy says.
    async fn get_image(&self, docker: &Docker, spec: &ContainerSpec) -> Result<(), ContainerError> {
        let image = spec.image.as_str();
        let present = map::looks_locally(spec.pull) && Self::has_image(docker, image).await?;
        match map::pull_step(spec.pull, present) {
            PullStep::Keep => Ok(()),
            PullStep::Missing => Err(ContainerError::new(
                ErrorKind::ImageNotFound,
                format!("create {}: image {image} is not on the machine, and the pull policy is never", spec.name),
            )),
            PullStep::Pull => self.pull(docker, image).await,
        }
    }

    /// Whether the machine has `image`.
    async fn has_image(docker: &Docker, image: &str) -> Result<bool, ContainerError> {
        match docker.inspect_image(image).await {
            Ok(_) => Ok(true),
            Err(e) if status_code(&e) == Some(404) => Ok(false),
            Err(e) => Err(fail("inspect image", image, &e)),
        }
    }

    /// Pulls `image` with the credentials found for it; a failed pull is the error, never a local image.
    async fn pull(&self, docker: &Docker, image: &str) -> Result<(), ContainerError> {
        let reference = map::pull_reference(image);
        let options = CreateImageOptionsBuilder::new().from_image(&reference).build();
        let auth::Lookup { credentials, source } =
            auth::lookup(self.docker_config.as_deref(), image, auth::HELPER_LIMIT).await;
        let mut pull = docker.create_image(Some(options), None, credentials);
        while let Some(progress) = pull.next().await {
            if let Err(e) = progress {
                return Err(pull_failed(image, &e, &source));
            }
        }
        Ok(())
    }

    async fn create_unscrubbed(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        spec.check_sysctls()?;
        spec.check_ulimits()?;
        spec.check_runtime()?;
        let name = spec.name.as_str();
        let docker = self.docker().await?;
        let mut lost = None;
        if let Some(found) = self.find(docker, name).await? {
            spec.check_owner(found.label(PREFIX_LABEL))?;
            if !Self::lost_secret_files(docker, name, &found).await? {
                return Ok(());
            }
            lost = Some(found.id);
        }
        if let Some(bad) = map::bad_env_name(spec) {
            return Err(ContainerError::new(
                ErrorKind::InvalidSpec,
                format!("create {name}: environment variable name {bad:?} is empty or holds `=`"),
            ));
        }
        self.get_image(docker, spec).await?;
        let body = if spec.secret_files {
            let image = docker.inspect_image(&spec.image).await.map_err(|e| fail("inspect image", &spec.image, &e))?;
            let config = image.config.unwrap_or_default();
            map::secret_create_body(spec, config.entrypoint.as_deref(), config.cmd.as_deref())?
        } else {
            map::create_body(spec)
        };
        // Last, as its labels are gone with it; by its id, so that a container that another caller made in its place
        // meanwhile stays.
        if let Some(id) = lost {
            Self::remove_id(docker, name, &id).await?;
        }
        let options = CreateContainerOptionsBuilder::new().name(name).build();
        match docker.create_container(Some(options), body).await {
            Ok(_) => Ok(()),
            // Created by someone else since the inspect.
            Err(e) if status_code(&e) == Some(409) => match self.find(docker, name).await? {
                Some(found) => spec.check_owner(found.label(PREFIX_LABEL)),
                None => Ok(()),
            },
            Err(e) => Err(fail("create", name, &e)),
        }
    }

    /// The found container `name` if it is `Created`, with its read-only root flag and mounts; else `Conflict`, for
    /// `action` such as `copy into`.
    async fn created(
        &self,
        docker: &Docker,
        action: &str,
        name: &str,
    ) -> Result<(Found, bool, Vec<MountTarget>), ContainerError> {
        let found = self.find(docker, name).await?.ok_or_else(|| conflict(action, name))?;
        let status = Self::status(name, &found)?;
        if status != ContainerStatus::Created {
            return Err(ContainerError::new(
                ErrorKind::Conflict,
                format!("{action} {name}: the container is {status:?}, not created"),
            ));
        }
        let host_config = found.info.host_config.as_ref();
        let read_only_root = host_config.and_then(|h| h.readonly_rootfs).unwrap_or(false);
        let tmpfs = host_config.and_then(|h| h.tmpfs.as_ref());
        let mounts = map::mount_targets(found.info.mounts.as_deref().unwrap_or_default(), tmpfs);
        Ok((found, read_only_root, mounts))
    }

    /// Starts the created container `found`, writing `files` to the stdin of its wrapper when it was made with
    /// secret files; the state and the checks are the caller's.
    async fn start_found(docker: &Docker, name: &str, found: &Found, files: &[CopyFile]) -> Result<(), ContainerError> {
        let config = found.info.config.as_ref();
        if !map::has_secret_wrapper(config.and_then(|c| c.entrypoint.as_deref())) {
            if !files.is_empty() {
                return Err(ContainerError::new(
                    ErrorKind::InvalidSpec,
                    format!("start {name}: the container was made without secret_files"),
                ));
            }
            return Self::start_id(docker, name, &found.id).await;
        }
        let host_config = found.info.host_config.as_ref();
        let tmpfs = host_config.and_then(|h| h.tmpfs.as_ref());
        let mounts = map::mount_targets(found.info.mounts.as_deref().unwrap_or_default(), tmpfs);
        let paths = secret_paths(name, files, &mounts)?;
        let options = AttachContainerOptionsBuilder::new().stdin(true).stream(true).build();
        let AttachContainerResults { output, mut input } =
            docker.attach_container(&found.id, Some(options)).await.map_err(|e| fail("start", name, &e))?;
        match docker.start_container(&found.id, None::<StartContainerOptions>).await {
            Ok(()) => {}
            // Started by someone else since the inspect: that caller writes the files; a container runs at most once.
            Err(e) if status_code(&e) == Some(304) => return Ok(()),
            Err(e) => return Err(fail("start", name, &e)),
        }
        // Another caller started it since the inspect and it ended, so this start ran it a second time. It has not got
        // the files, so its command waits: ended by its id, and not left waiting nor told as one that never ran.
        let info = docker.inspect_container(&found.id, None::<InspectContainerOptions>).await;
        if map::ran_before(&info.map_err(|e| fail("start", name, &e))?) {
            return match docker.kill_container(&found.id, None::<KillContainerOptions>).await {
                Ok(()) => Ok(()),
                Err(e) if matches!(status_code(&e), Some(404 | 409)) => Ok(()),
                Err(e) => Err(fail("start", name, &e)),
            };
        }
        let write_failed = |e: std::io::Error| {
            ContainerError::new(ErrorKind::Other, format!("start {name}: cannot write the secret files: {e}"))
        };
        input.write_all(&map::secret_stdin(files, &paths)).await.map_err(write_failed)?;
        input.shutdown().await.map_err(write_failed)?;
        // Docker copies what it got into the container's stdin and closes it (`StdinOnce`), but may hold the attach
        // open until the container stops (`daemon/attach.go`), so reading it to its end could wait as long as the
        // command runs. A stdin-only attach sends nothing back: drop it here. Files that did not arrive are the
        // wrapper's to report, with exit 1 before the command.
        drop(output);
        Ok(())
    }

    /// Starts the container `id`; started by someone else since the inspect is `Ok`.
    async fn start_id(docker: &Docker, name: &str, id: &str) -> Result<(), ContainerError> {
        match docker.start_container(id, None::<StartContainerOptions>).await {
            Ok(()) => Ok(()),
            Err(e) if status_code(&e) == Some(304) => Ok(()),
            Err(e) => Err(fail("start", name, &e)),
        }
    }

    /// Sends each of `uploads` into the container `id`, for `action` on `name`.
    async fn upload(
        docker: &Docker,
        action: &str,
        name: &str,
        id: &str,
        uploads: Vec<Upload>,
    ) -> Result<(), ContainerError> {
        for upload in uploads {
            let options = UploadToContainerOptionsBuilder::new().path(&upload.dir).build();
            let body = bollard::body_full(upload.tar.into());
            docker.upload_to_container(id, Some(options), body).await.map_err(|e| fail(action, name, &e))?;
        }
        Ok(())
    }

    /// What Docker's archive stat finds at `path` of the container `id`: its 404 is [`Stat::Missing`].
    async fn stat(docker: &Docker, name: &str, id: &str, path: String) -> Stat {
        let options = ContainerArchiveInfoOptionsBuilder::new().path(&path).build();
        match docker.get_container_archive_info(id, Some(options)).await {
            Ok(stat) => map::stat_of(stat.file_mode, &stat.link_target),
            Err(e) if status_code(&e) == Some(404) => Stat::Missing,
            Err(e) => Stat::Failed(fail(MAKE, name, &e)),
        }
    }

    /// Gives `take` the lines of the log of the container `id` from the second of `from` on, or the last `tail` of
    /// them.
    async fn read_lines(
        docker: &Docker,
        name: &str,
        id: &str,
        tail: &str,
        from: Option<LogCursor>,
        mut take: impl FnMut(LogLine) + Send,
    ) -> Result<(), ContainerError> {
        let since = map::since(name, from)?;
        let options = LogsOptionsBuilder::new().follow(false).stdout(true).stderr(true).timestamps(true);
        let mut stream = docker.logs(id, Some(options.tail(tail).since(since).build()));
        while let Some(frame) = stream.next().await {
            match frame {
                Ok(frame) => take(map::log_line(name, frame)?),
                Err(e) if status_code(&e) == Some(404) => return Err(conflict("logs of", name)),
                Err(e) => return Err(map::log_read_failed(name, &e)),
            }
        }
        Ok(())
    }

    /// Removes the container `id`, forced, with its anonymous volumes; gone already or being removed is `Ok`.
    async fn remove_id(docker: &Docker, name: &str, id: &str) -> Result<(), ContainerError> {
        let options = RemoveContainerOptionsBuilder::new().force(true).v(true).build();
        match docker.remove_container(id, Some(options)).await {
            Ok(()) => Ok(()),
            Err(e) if matches!(status_code(&e), Some(404 | 409)) => Ok(()),
            Err(e) => Err(fail("remove", name, &e)),
        }
    }
}

/// An open follow of a container's log: Docker's frames and the counter of the cursor.
struct Follow {
    frames: Pin<Box<dyn futures::Stream<Item = Result<LogOutput, DockerError>> + Send>>,
    counter: Counter,
    name: String,
}

/// A container found by its exact name.
struct Found {
    id: String,
    info: ContainerInspectResponse,
}

impl Found {
    /// The value of its label `key`.
    fn label(&self, key: &str) -> Option<&String> {
        self.info.config.as_ref()?.labels.as_ref()?.get(key)
    }
}

/// The error of a failed pull of `image`: `ImageNotFound` when the registry has no such image, else the kind of
/// [`kind_of`]; the message ends with `source`, where its credentials came from.
fn pull_failed(image: &str, error: &DockerError, source: &str) -> ContainerError {
    let kind = if map::image_unknown(error) { ErrorKind::ImageNotFound } else { kind_of(error) };
    ContainerError::new(kind, format!("pull {image}: {} ({source})", message_of(error)))
}

fn conflict(action: &str, name: &str) -> ContainerError {
    ContainerError::new(ErrorKind::Conflict, format!("{action} {name}: no container of that name"))
}

fn label_filter(label: &Label) -> HashMap<&'static str, Vec<String>> {
    HashMap::from([("label", vec![format!("{}={}", label.key, label.value)])])
}

/// Sorts a refusal of a sweep: `DaemonUnavailable` ends the sweep, anything else is a skip with Docker's message.
fn skip_or_end(swept: &mut Swept, resource: Resource, name: &str, error: &DockerError) -> Result<(), ContainerError> {
    if kind_of(error) == ErrorKind::DaemonUnavailable {
        return Err(fail("sweep", name, error));
    }
    swept.skipped.push(Skipped::new(resource, name, message_of(error)));
    Ok(())
}

/// So that a host gives it as it is, such as to [`ContainerActor::generic`](crate::ContainerActor::generic).
impl From<DockerRuntime> for std::sync::Arc<dyn ContainerRuntime> {
    fn from(runtime: DockerRuntime) -> Self {
        std::sync::Arc::new(runtime)
    }
}

#[async_trait]
impl ContainerRuntime for DockerRuntime {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.create_unscrubbed(spec)
            .await
            .map_err(|error| ContainerError::new(error.kind, map::scrub(&error.message, spec)))
    }

    async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        let docker = self.docker().await?;
        let (found, read_only_root, mounts) = self.created(docker, "copy into", name).await?;
        let uploads = map::uploads(name, files, read_only_root, &mounts)?;
        Self::upload(docker, "copy into", name, &found.id, uploads).await
    }

    async fn make_dirs(&self, name: &str, dirs: &[CopyDir]) -> Result<(), ContainerError> {
        let docker = self.docker().await?;
        let (container, read_only_root, mounts) = self.created(docker, MAKE, name).await?;
        let mut to_make = ToMake::default();
        let mut saw_missing = false;
        for (parts, mode) in dirs::named(name, dirs, read_only_root, &mounts)? {
            let found = dirs::walk(name, &parts, |path| Self::stat(docker, name, &container.id, path)).await?;
            saw_missing |= !found.missing.is_empty();
            to_make.add(name, found, mode)?;
        }
        // Docker's 404 also answers for a container removed since the inspect.
        if saw_missing && self.find(docker, name).await?.is_none() {
            return Err(conflict(MAKE, name));
        }
        let made = to_make.finish(name, read_only_root, &mounts)?;
        Self::upload(docker, MAKE, name, &container.id, map::dir_uploads(name, &made)?).await
    }

    async fn start(&self, name: &str) -> Result<(), ContainerError> {
        self.start_with_files(name, &[]).await
    }

    async fn start_with_files(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        let docker = self.docker().await?;
        let found = self.find(docker, name).await?.ok_or_else(|| conflict("start", name))?;
        if Self::status(name, &found)? != ContainerStatus::Created {
            return Ok(()); // running or ended: a container runs at most once
        }
        Self::start_found(docker, name, &found, files).await
    }

    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        let docker = self.docker().await?;
        let Some(mut found) = self.find(docker, name).await? else { return Ok(ContainerStatus::Missing) };
        if map::may_be_out_of_memory(&found.info, SystemTime::now()) {
            Self::look_again(docker, vec![&mut found.info]).await?;
        }
        if Self::lost_secret_files(docker, name, &found).await? {
            return Ok(ContainerStatus::Failed { code: Some(1), reason: SECRET_FILES_LOST.to_owned() });
        }
        Self::status(name, &found)
    }

    async fn has_label(&self, name: &str, label: &Label) -> Result<Option<bool>, ContainerError> {
        let docker = self.docker().await?;
        let found = self.find(docker, name).await?;
        Ok(found.map(|found| found.label(&label.key) == Some(&label.value)))
    }

    async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError> {
        let docker = self.docker().await?;
        let found = self.find(docker, name).await?.ok_or_else(|| conflict("logs of", name))?;
        let tail = tail_lines.to_string();
        let options = LogsOptionsBuilder::new().follow(false).stdout(true).stderr(true).tail(&tail).build();
        let mut stream = docker.logs(&found.id, Some(options));
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(chunk) => bytes.extend_from_slice(chunk.as_ref()),
                Err(e) if status_code(&e) == Some(404) => return Err(conflict("logs of", name)),
                Err(e) => return Err(map::log_read_failed(name, &e)),
            }
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn logs_since(
        &self,
        name: &str,
        cursor: Option<LogCursor>,
        max_lines: u32,
    ) -> Result<LogPage, ContainerError> {
        check_max_lines(name, max_lines)?;
        let since = map::since(name, cursor)?;
        let docker = self.docker().await?;
        let found = self.find(docker, name).await?.ok_or_else(|| conflict("logs of", name))?;
        let options =
            LogsOptionsBuilder::new().follow(false).stdout(true).stderr(true).timestamps(true).since(since).build();
        let mut stream = docker.logs(&found.id, Some(options));
        let mut pager = Pager::new(cursor, max_lines);
        while !pager.is_full() {
            match stream.next().await {
                Some(Ok(frame)) => pager.push(map::log_line(name, frame)?),
                Some(Err(e)) if status_code(&e) == Some(404) => return Err(conflict("logs of", name)),
                Some(Err(e)) => return Err(map::log_read_failed(name, &e)),
                None => break,
            }
        }
        Ok(pager.finish()) // dropping the stream ends the read
    }

    async fn logs_tail(&self, name: &str, max_lines: u32) -> Result<Vec<FollowedLine>, ContainerError> {
        check_max_lines(name, max_lines)?;
        let docker = self.docker().await?;
        let found = self.find(docker, name).await?.ok_or_else(|| conflict("logs of", name))?;
        let mut first: Option<i64> = None;
        Self::read_lines(docker, name, &found.id, &max_lines.to_string(), None, |line| {
            let second = line.time.timestamp();
            first = Some(first.map_or(second, |first| first.min(second)));
        })
        .await?;
        let Some(first) = first else { return Ok(Vec::new()) };
        // Docker's tail does not say how many lines of its first second come before it, which the cursors count.
        let from = Some(LogCursor::of(first, 0));
        let mut tail = Tail::new(from, max_lines);
        Self::read_lines(docker, name, &found.id, "all", from, |line| tail.push(line)).await?;
        Ok(tail.finish())
    }

    async fn follow_logs(&self, name: &str, cursor: Option<LogCursor>) -> Result<LogFollow, ContainerError> {
        let since = map::since(name, cursor)?;
        let docker = self.docker().await?;
        let found = self.find(docker, name).await?.ok_or_else(|| conflict("follow the logs of", name))?;
        let options =
            LogsOptionsBuilder::new().follow(true).stdout(true).stderr(true).timestamps(true).since(since).build();
        // Docker follows only a running container: it ends the read of a created or ended one after its lines.
        let frames = Box::pin(docker.clone().with_timeout(Duration::MAX).logs(&found.id, Some(options)));
        let read = Follow { frames, counter: Counter::new(cursor), name: name.to_owned() };
        let lines = futures::stream::unfold(Some(read), |read| async move {
            let mut read = read?;
            loop {
                let error = match read.frames.next().await {
                    None => return None,
                    Some(Ok(frame)) => match map::log_line(&read.name, frame) {
                        Ok(line) => match read.counter.follow(line) {
                            Some(followed) => return Some((Ok(followed), Some(read))),
                            None => continue, // before the cursor
                        },
                        Err(error) => error,
                    },
                    // Removed, or being removed, before the read started: an end, as a removal during the read is.
                    Some(Err(e)) if matches!(status_code(&e), Some(404 | 409)) => return None,
                    Some(Err(e)) => map::log_read_failed(&read.name, &e),
                };
                return Some((Err(error), None)); // the last item
            }
        });
        Ok(Box::pin(lines.fuse())) // a read after the end gives the end again: `Unfold` alone panics there
    }

    async fn copy_out(&self, name: &str, path: &str, limits: CopyLimits) -> Result<CopyOut, ContainerError> {
        let collector = Collector::new(name, path, limits)?;
        let docker = self.docker().await?;
        let found = self.find(docker, name).await?.ok_or_else(|| conflict("copy out of", name))?;
        let options = DownloadFromContainerOptionsBuilder::new().path(collector.root()).build();
        let stream = docker.download_from_container(&found.id, Some(options));
        match archive::settle(name, archive::read_archive(Box::pin(stream), collector).await)? {
            Some(out) => Ok(out),
            // Docker's 404: a missing path, unless the container was removed during the call.
            None => match self.find(docker, name).await? {
                Some(_) => Ok(CopyOut::default()),
                None => Err(conflict("copy out of", name)),
            },
        }
    }

    async fn stop(&self, name: &str, grace: Duration) -> Result<(), ContainerError> {
        let docker = self.docker().await?;
        let Some(found) = self.find(docker, name).await? else { return Ok(()) };
        if Self::status(name, &found)? != ContainerStatus::Running {
            return Ok(()); // created stays created, an ended one keeps its end
        }
        let seconds = grace.as_secs() + u64::from(grace.subsec_nanos() > 0);
        let options = StopContainerOptionsBuilder::new().t(i32::try_from(seconds).unwrap_or(i32::MAX)).build();
        let docker = docker.clone().with_timeout(grace.saturating_add(STOP_SLACK));
        match docker.stop_container(&found.id, Some(options)).await {
            Ok(()) => Ok(()),
            Err(e) if matches!(status_code(&e), Some(304 | 404)) => Ok(()), // stopped or removed since the inspect
            Err(e) => Err(fail("stop", name, &e)),
        }
    }

    async fn remove(&self, name: &str) -> Result<(), ContainerError> {
        let docker = self.docker().await?;
        match self.find(docker, name).await? {
            Some(found) => Self::remove_id(docker, name, &found.id).await,
            None => Ok(()),
        }
    }

    async fn list(&self, label: &Label) -> Result<Vec<ContainerSummary>, ContainerError> {
        let docker = self.docker().await?;
        let filter = label_filter(label);
        let options = ListContainersOptionsBuilder::new().all(true).filters(&filter).build();
        let what = format!("{}={}", label.key, label.value);
        let listed = docker.list_containers(Some(options)).await.map_err(|e| fail("list", &what, &e))?;
        let mut infos = Vec::new();
        for id in listed.into_iter().filter_map(|c| c.id) {
            let info = match docker.inspect_container(&id, None::<InspectContainerOptions>).await {
                Ok(info) => info,
                Err(e) if status_code(&e) == Some(404) => continue, // removed since the list
                Err(e) => return Err(fail("inspect", &id, &e)),
            };
            let unsure = map::may_be_out_of_memory(&info, SystemTime::now()); // now, as a long list takes a while
            infos.push((info, unsure));
        }
        let unsure = infos.iter_mut().filter(|(_, unsure)| *unsure).map(|(info, _)| info).collect();
        Self::look_again(docker, unsure).await?;
        // None when Docker reports no state.
        let mut summaries: Vec<_> = infos.iter().filter_map(|(info, _)| map::summary(info)).collect();
        summaries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(summaries)
    }

    async fn ensure_network(&self, spec: &NetworkSpec) -> Result<(), ContainerError> {
        spec.check_isolation()?;
        let docker = self.docker().await?;
        // An older daemon can report the isolated modes in its options without implementing them.
        map::check_network(spec, docker.client_version())?;
        let name = spec.name.as_str();
        // The flags of the network named exactly `name`; `None` when there is none.
        let existing = || async {
            match docker.inspect_network(name, None::<InspectNetworkOptions>).await {
                Ok(network) if network.name.as_deref() == Some(name) => Ok(Some(map::network_flags(&network))),
                Ok(_) => Ok(None),
                Err(e) if status_code(&e) == Some(404) => Ok(None),
                Err(e) => Err(fail("inspect network", name, &e)),
            }
        };
        let compare = |(internal, isolated)| {
            for (flag, actual, expected) in
                [("internal", internal, spec.internal), ("isolated", isolated, spec.isolated)]
            {
                if actual != expected {
                    return Err(ContainerError::new(
                        ErrorKind::Conflict,
                        format!("ensure network {name}: it exists with {flag} = {actual}, not {expected}"),
                    ));
                }
            }
            Ok(())
        };
        if let Some(flags) = existing().await? {
            return compare(flags);
        }
        match docker.create_network(map::network_request(spec)).await {
            Ok(_) => Ok(()),
            Err(e) if status_code(&e) == Some(409) => match existing().await? {
                Some(flags) => compare(flags),
                None => Err(map::create_network_failed(name, &e)),
            },
            Err(e) => Err(map::create_network_failed(name, &e)),
        }
    }

    async fn remove_network(&self, name: &str) -> Result<NetworkRemoval, ContainerError> {
        let docker = self.docker().await?;
        // Docker's delete also takes an id or a prefix of one: delete only the id found under the exact name.
        let id = match docker.inspect_network(name, None::<InspectNetworkOptions>).await {
            Ok(network) if network.name.as_deref() == Some(name) => network.id,
            Ok(_) => return Ok(NetworkRemoval::Absent),
            Err(e) if status_code(&e) == Some(404) => return Ok(NetworkRemoval::Absent),
            Err(e) => return Err(fail("inspect network", name, &e)),
        };
        let Some(id) = id else {
            return Err(ContainerError::new(ErrorKind::Other, format!("remove network {name}: Docker gave no id")));
        };
        match docker.remove_network(&id).await {
            Ok(()) => Ok(NetworkRemoval::Removed),
            Err(e) if status_code(&e) == Some(404) => Ok(NetworkRemoval::Absent), // removed since the inspect
            // Active endpoints: 403, and 409 on some versions.
            Err(e) if matches!(status_code(&e), Some(403 | 409)) => Ok(NetworkRemoval::InUse),
            Err(e) => Err(fail("remove network", name, &e)),
        }
    }

    async fn inspect_network(&self, name: &str) -> Result<Option<NetworkInfo>, ContainerError> {
        let docker = self.docker().await?;
        match docker.inspect_network(name, None::<InspectNetworkOptions>).await {
            Ok(network) => Ok(map::network_info(&network, name, docker.client_version())),
            Err(e) if status_code(&e) == Some(404) => Ok(None),
            Err(e) => Err(fail("inspect network", name, &e)),
        }
    }

    async fn ensure_volume(&self, spec: &VolumeSpec) -> Result<(), ContainerError> {
        let docker = self.docker().await?;
        // Docker returns an existing volume of that name unchanged.
        let request = VolumeCreateRequest {
            name: Some(spec.name.clone()),
            labels: Some(map::hash_map(&spec.labels)),
            ..Default::default()
        };
        docker.create_volume(request).await.map(drop).map_err(|e| fail("ensure volume", &spec.name, &e))
    }

    async fn sweep(&self, label: &Label) -> Result<Swept, ContainerError> {
        let docker = self.docker().await?;
        let filter = label_filter(label);
        let what = format!("{}={}", label.key, label.value);
        let mut swept = Swept::default();

        let options = ListContainersOptionsBuilder::new().all(true).filters(&filter).build();
        let containers = docker.list_containers(Some(options)).await.map_err(|e| fail("sweep", &what, &e))?;
        for container in containers {
            let Some(id) = container.id else { continue };
            let name = container.names.and_then(|n| n.into_iter().next()).unwrap_or_else(|| id.clone());
            let name = name.trim_start_matches('/').to_owned();
            let options = RemoveContainerOptionsBuilder::new().force(true).v(true).build();
            match docker.remove_container(&id, Some(options)).await {
                Ok(()) => swept.containers.push(name),
                Err(e) if map::gone(Resource::Container, &e) => {} // gone, or another caller removes it
                Err(e) => skip_or_end(&mut swept, Resource::Container, &name, &e)?,
            }
        }

        let options = ListNetworksOptionsBuilder::new().filters(&filter).build();
        let networks = docker.list_networks(Some(options)).await.map_err(|e| fail("sweep", &what, &e))?;
        for network in networks {
            let (Some(id), Some(name)) = (network.id, network.name) else { continue };
            match docker.remove_network(&id).await {
                Ok(()) => swept.networks.push(name),
                Err(e) if map::gone(Resource::Network, &e) => {}
                Err(e) => skip_or_end(&mut swept, Resource::Network, &name, &e)?,
            }
        }

        let options = ListVolumesOptionsBuilder::new().filters(&filter).build();
        let volumes = docker.list_volumes(Some(options)).await.map_err(|e| fail("sweep", &what, &e))?;
        for volume in volumes.volumes.unwrap_or_default() {
            match docker.remove_volume(&volume.name, None::<RemoveVolumeOptions>).await {
                Ok(()) => swept.volumes.push(volume.name),
                Err(e) if map::gone(Resource::Volume, &e) => {}
                Err(e) => skip_or_end(&mut swept, Resource::Volume, &volume.name, &e)?,
            }
        }
        swept.containers.sort();
        swept.networks.sort();
        swept.volumes.sort();
        Ok(swept)
    }

    async fn info(&self) -> Result<RuntimeInfo, ContainerError> {
        let docker = self.docker().await?;
        let version = docker.version().await.map_err(|e| fail("read", "docker /version", &e))?;
        let system = docker.info().await.map_err(|e| fail("read", "docker /info", &e))?;
        map::runtime_info(&version, &system)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};
    use tokio::io::AsyncBufReadExt;

    use super::*;

    /// A runtime on a socket file with no daemon behind it: bound once, then closed. `tag` keeps tests apart.
    fn dead_socket(tag: &str) -> (std::path::PathBuf, DockerRuntime) {
        let path = std::env::temp_dir().join(format!("cicada-ctr-{}-{tag}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        let runtime = DockerRuntime::connect_to(&format!("unix://{}", path.display())).unwrap();
        (path, runtime)
    }

    #[test]
    fn connect_to_refuses_a_missing_socket_and_an_unsupported_scheme() {
        let missing = DockerRuntime::connect_to("unix:///nonexistent/cicada/docker.sock").unwrap_err();
        assert_eq!(missing.kind, ErrorKind::DaemonUnavailable, "{missing}");
        for host in ["https://docker.example:2376", "ssh://user@docker.example"] {
            assert_eq!(DockerRuntime::connect_to(host).unwrap_err().kind, ErrorKind::Other, "{host}");
        }
        DockerRuntime::connect_to("tcp://127.0.0.1:1").unwrap();
    }

    /// Scenario: A context whose socket is missing.
    #[test]
    fn a_context_whose_socket_is_missing_is_daemon_unavailable_naming_both() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("contexts/meta/2d89b732b01a00a2d1675ed3cee9fd0f965daadf90603c989dd3afd4569c6896");
        std::fs::create_dir_all(&meta).unwrap();
        let host = "unix:///nonexistent/cicada/orbstack.sock";
        std::fs::write(meta.join("meta.json"), format!(r#"{{"Endpoints": {{"docker": {{"Host": "{host}"}}}}}}"#))
            .unwrap();
        let inputs = context::Inputs {
            docker_host: false,
            docker_context: Some("orbstack"),
            config_dir: Some(dir.path()),
            socket_exists: true,
        };
        let error = DockerRuntime::client_from(&inputs).unwrap_err();
        assert_eq!(error.kind, ErrorKind::DaemonUnavailable, "{error}");
        assert!(
            error.message.starts_with(&format!("connect to {host} of context orbstack from DOCKER_CONTEXT: ")),
            "{error}"
        );
    }

    /// A context's live socket is connected as `connect_to` connects it, without contacting the daemon.
    #[tokio::test]
    async fn a_context_endpoint_is_connected_as_connect_to() {
        let (path, _) = dead_socket("context");
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.json"), r#"{"currentContext": "orbstack"}"#).unwrap();
        let meta = dir.path().join("contexts/meta/2d89b732b01a00a2d1675ed3cee9fd0f965daadf90603c989dd3afd4569c6896");
        std::fs::create_dir_all(&meta).unwrap();
        let host = format!("unix://{}", path.display());
        std::fs::write(meta.join("meta.json"), format!(r#"{{"Endpoints": {{"docker": {{"Host": "{host}"}}}}}}"#))
            .unwrap();
        let inputs = context::Inputs {
            docker_host: false,
            docker_context: None,
            config_dir: Some(dir.path()),
            socket_exists: false,
        };
        let runtime = DockerRuntime::with_client(DockerRuntime::client_from(&inputs).unwrap());
        let error = runtime.info().await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::DaemonUnavailable, "{error}");
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn a_socket_without_a_daemon_is_daemon_unavailable_and_not_kept() {
        let (path, runtime) = dead_socket("inspect");
        for _ in 0..2 {
            let error = runtime.inspect("job-1").await.unwrap_err();
            assert_eq!(error.kind, ErrorKind::DaemonUnavailable, "{error}");
            assert!(error.is_retryable());
        }
        assert!(!runtime.negotiated.initialized(), "a failed agreement is not kept");
        let error = runtime.sweep(&Label::new("run", "a")).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::DaemonUnavailable);
        std::fs::remove_file(path).unwrap();
    }

    /// Scenario: Docker is stopped, so its socket is gone: `new` gives a runtime, whose calls say so, where `connect`
    /// fails. The test runs itself again with `DOCKER_HOST` set, as setting it here would need `unsafe`.
    #[tokio::test]
    async fn new_without_a_socket_gives_a_runtime_whose_calls_are_daemon_unavailable() {
        let host = "unix:///nonexistent/cicada-no-docker.sock";
        if std::env::var("DOCKER_HOST").as_deref() != Ok(host) {
            let name = "docker::tests::new_without_a_socket_gives_a_runtime_whose_calls_are_daemon_unavailable";
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name])
                .env("DOCKER_HOST", host)
                .output()
                .unwrap();
            let shown = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success() && shown.contains("1 passed"), "{shown}");
            return;
        }
        assert_eq!(DockerRuntime::connect().unwrap_err().kind, ErrorKind::DaemonUnavailable);
        let runtime = DockerRuntime::new();
        for _ in 0..2 {
            let error = runtime.info().await.unwrap_err();
            assert_eq!(error.kind, ErrorKind::DaemonUnavailable, "{error}");
        }
    }

    #[tokio::test]
    async fn isolation_checks_precede_network_requests() {
        let (path, runtime) = dead_socket("network-isolation");
        let mut spec = NetworkSpec::new("net");
        spec.isolated = true;
        let error = runtime.ensure_network(&spec).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidSpec, "{error}");
        assert!(!runtime.negotiated.initialized());

        let version = ClientVersion { major_version: 1, minor_version: 47 };
        let agreed = Docker::connect_with_unix(path.to_str().unwrap(), 1, &version).unwrap();
        runtime.negotiated.set(agreed).unwrap();
        spec.internal = true;
        let error = runtime.ensure_network(&spec).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn a_follow_without_a_daemon_fails_the_call_and_a_cursor_past_2038_fails_first() {
        let (path, runtime) = dead_socket("follow");
        let error = runtime.follow_logs("job-1", None).await.err().expect("no follow");
        assert_eq!(error.kind, ErrorKind::DaemonUnavailable, "{error}");
        let late: LogCursor = "4000000000:0".parse().unwrap();
        let error = runtime.follow_logs("job-1", Some(late)).await.err().expect("no follow");
        assert_eq!(error.kind, ErrorKind::Other, "{error}");
        std::fs::remove_file(path).unwrap();
    }

    /// Scenario: No daemon behind the socket.
    #[tokio::test]
    async fn info_without_a_daemon_is_daemon_unavailable_twice() {
        let (path, runtime) = dead_socket("info");
        for _ in 0..2 {
            let error = runtime.info().await.unwrap_err();
            assert_eq!(error.kind, ErrorKind::DaemonUnavailable, "{error}");
        }
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn every_error_of_create_is_scrubbed() {
        let (path, runtime) = dead_socket("create");
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        // A secret that the message of the failed connection holds.
        spec.secret_env.insert("TOKEN".into(), "docker".into());
        let error = runtime.create(&spec).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::DaemonUnavailable);
        assert!(error.message.starts_with("connect to ***: "), "{error}");
        assert!(!error.message.contains("docker"), "{error}");
        std::fs::remove_file(path).unwrap();
    }

    /// A Docker that answers from a script, on a socket.
    struct ScriptedDocker {
        path: PathBuf,
        runtime: DockerRuntime,
        /// Every container it was asked to inspect, in order.
        inspected: Arc<Mutex<Vec<String>>>,
        serving: tokio::task::JoinHandle<()>,
    }

    impl Drop for ScriptedDocker {
        fn drop(&mut self) {
            self.serving.abort();
            let _ = std::fs::remove_file(&self.path);
        }
    }

    impl ScriptedDocker {
        /// Has the containers of `script`, each with its answers to an inspect in order, of which the last repeats; a
        /// text is an error, `gone` a 404 and any other a 500. A container's name is also its id. The answer of
        /// `events` is the list of Docker's events, and `silent` never comes.
        fn new(tag: &str, script: Vec<(String, Vec<Value>)>) -> Self {
            let path = std::env::temp_dir().join(format!("cicada-ctr-{}-{tag}.sock", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let listener = tokio::net::UnixListener::bind(&path).unwrap();
            let inspected = Arc::new(Mutex::new(Vec::new()));
            let asked = inspected.clone();
            let serving = tokio::spawn(async move {
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let mut stream = tokio::io::BufReader::new(stream);
                    let (mut request, mut line) = (String::new(), String::new());
                    stream.read_line(&mut request).await.unwrap();
                    while stream.read_line(&mut line).await.unwrap() > 2 {
                        line.clear();
                    }
                    let name = match request.split_once("/containers/") {
                        Some((_, path)) => path.split_once("/json").map(|(name, _)| name),
                        None => Some("events"),
                    };
                    let answer = match name {
                        None => script.iter().map(|(name, _)| json!({"Id": name})).collect(), // `/containers/json`
                        Some(name) => {
                            let mut asked = asked.lock().unwrap();
                            let before = asked.iter().filter(|other| *other == name).count();
                            asked.push(name.to_owned());
                            let answers = &script.iter().find(|(other, _)| other == name).unwrap().1;
                            answers[before.min(answers.len() - 1)].clone()
                        }
                    };
                    if answer == "silent" {
                        std::future::pending::<()>().await;
                    }
                    let (code, body) = match answer.as_str() {
                        None => (200, answer),
                        Some("gone") => (404, json!({"message": "No such container"})),
                        Some(error) => (500, json!({"message": error})),
                    };
                    let body = match (name, &body) {
                        (Some("events"), Value::Array(events)) => {
                            events.iter().map(|event| format!("{event}\n")).collect()
                        }
                        _ => body.to_string(),
                    };
                    let head = format!(
                        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}",
                        body.len()
                    );
                    stream.write_all(format!("{head}\r\n\r\n{body}").as_bytes()).await.unwrap();
                }
            });
            let docker = Docker::connect_with_unix(path.to_str().unwrap(), 60, &API_FLOOR).unwrap();
            let runtime = DockerRuntime::new();
            runtime.negotiated.set(docker).unwrap();
            Self { path, runtime, inspected, serving }
        }

        fn looks(&self, name: &str) -> usize {
            self.inspected.lock().unwrap().iter().filter(|other| *other == name).count()
        }
    }

    /// An inspected container `name` with a memory limit that a kill ended just now, with Docker's `OOMKilled`.
    fn killed(name: &str, oom_killed: bool) -> Value {
        let now = cicada::time::format_instant(std::time::SystemTime::now().into());
        json!({
            "Id": name,
            "Name": format!("/{name}"),
            "State": {
                "Status": "exited", "ExitCode": 137, "OOMKilled": oom_killed, "Error": "", "FinishedAt": now,
            },
            "HostConfig": {"Memory": 32 << 20},
        })
    }

    fn out_of_memory() -> ContainerStatus {
        ContainerStatus::Failed { code: Some(137), reason: crate::OUT_OF_MEMORY.into() }
    }

    /// Scenario: Docker says that the container exited, and only then that it ran out of memory.
    #[tokio::test]
    async fn out_of_memory_that_docker_tells_late_is_the_end() {
        let answers = |name| vec![killed(name, false), killed(name, false), killed(name, true)];
        let script = ["one", "listed"].map(|name| (name.to_owned(), answers(name))).to_vec();
        let docker = ScriptedDocker::new("oom-late", script);
        assert_eq!(docker.runtime.inspect("one").await.unwrap(), out_of_memory());
        assert_eq!(docker.looks("one"), 3, "told as soon as Docker says it");
        let listed = docker.runtime.list(&Label::new("run", "a")).await.unwrap();
        assert!(listed.iter().all(|container| container.status == out_of_memory()), "{listed:?}");
        assert_eq!((listed.len(), docker.looks("listed")), (2, 3));
    }

    /// Scenario: A user killed the containers. A list of many of them waits once, not once for each.
    #[tokio::test]
    async fn a_killed_container_is_told_as_code_137_after_the_wait() {
        let script = (0..30).map(|i| format!("job-{i}")).map(|name| (name.clone(), vec![killed(&name, false)]));
        let docker = ScriptedDocker::new("oom-never", script.collect());
        let exited = ContainerStatus::Exited { code: 137 };
        let started = Instant::now();
        assert_eq!(docker.runtime.inspect("job-1").await.unwrap(), exited);
        assert!(started.elapsed() >= OOM_WAIT, "{:?}", started.elapsed());
        assert!(docker.looks("job-1") > 2, "{}", docker.looks("job-1"));

        let started = Instant::now();
        let listed = docker.runtime.list(&Label::new("run", "a")).await.unwrap();
        assert_eq!(listed.len(), 30);
        assert!(listed.iter().all(|container| container.status == exited), "{listed:?}");
        assert!(started.elapsed() >= OOM_WAIT, "{:?}", started.elapsed());
        assert!(started.elapsed() < OOM_WAIT * 10, "one wait for all: {:?}", started.elapsed());
    }

    /// Scenario: What Docker's events say of the starts of a container. Only an answer that came whole can say that
    /// there was no second one.
    #[tokio::test]
    async fn a_doubt_about_the_starts_is_not_one_start() {
        let start = || json!({"Type": "container", "Action": "start"});
        let cases = [
            ("none", json!([]), true),
            ("one", json!([start()]), true),
            ("two", json!([start(), start()]), false),
            ("refused", json!("no events"), false),
            ("broken", json!([start(), 7]), false),
            ("silent", json!("silent"), false),
        ];
        for (tag, answer, once) in cases {
            let docker = ScriptedDocker::new(&format!("events-{tag}"), vec![("events".into(), vec![answer])]);
            if tag == "silent" {
                tokio::time::pause();
            }
            let client = docker.runtime.docker().await.unwrap();
            assert_eq!(DockerRuntime::started_once(client, "one", SystemTime::now()).await, once, "{tag}");
        }
    }

    /// Scenario: Ends that Docker will not change any more.
    #[tokio::test]
    async fn any_other_end_is_told_at_the_first_look() {
        let with = |name: &str, pointer: &str, value: Value| {
            let mut info = killed(name, false);
            *info.pointer_mut(pointer).unwrap() = value;
            (name.to_owned(), vec![info])
        };
        let docker = ScriptedDocker::new(
            "oom-other",
            vec![
                with("code", "/State/ExitCode", json!(1)),
                with("error", "/State/Error", json!("lost")),
                with("old", "/State/FinishedAt", json!("2026-01-01T10:00:00.123456789+01:00")),
                with("running", "/State/Status", json!("running")),
                with("unlimited", "/HostConfig/Memory", json!(0)),
            ],
        );
        let expected = [
            ("code", ContainerStatus::Exited { code: 1 }),
            ("error", ContainerStatus::Failed { code: Some(137), reason: "lost".into() }),
            ("old", ContainerStatus::Exited { code: 137 }),
            ("running", ContainerStatus::Running),
            ("unlimited", ContainerStatus::Exited { code: 137 }),
        ];
        for (name, status) in &expected {
            assert_eq!(docker.runtime.inspect(name).await.unwrap(), *status, "{name}");
            assert_eq!(docker.looks(name), 1, "{name}");
        }
        let listed = docker.runtime.list(&Label::new("run", "a")).await.unwrap();
        assert!(listed.iter().map(|c| (c.name.as_str(), &c.status)).eq(expected.iter().map(|(n, s)| (*n, s))));
        assert!(expected.iter().all(|(name, _)| docker.looks(name) == 2));
    }

    /// Scenario: The container is removed, or Docker fails, before the second look. A failure is an error, which a
    /// caller tries again, as the end that is known may be the wrong one.
    #[tokio::test]
    async fn a_second_look_that_finds_nothing_keeps_the_end_and_one_that_fails_is_an_error() {
        let script = ["gone", "boom"].map(|then| (then.to_owned(), vec![killed(then, false), json!(then)]));
        let docker = ScriptedDocker::new("oom-gone", script.to_vec());
        assert_eq!(docker.runtime.inspect("gone").await.unwrap(), ContainerStatus::Exited { code: 137 });
        let error = docker.runtime.inspect("boom").await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::Other, "{error}");
        assert_eq!((docker.looks("gone"), docker.looks("boom")), (2, 2));
    }

    #[test]
    fn debug_shows_no_client() {
        let (path, runtime) = dead_socket("debug");
        assert_eq!(format!("{runtime:?}"), "DockerRuntime { negotiated: false, .. }");
        let runtime = runtime.docker_config("/srv/factory/.docker");
        assert_eq!(format!("{runtime:?}"), "DockerRuntime { negotiated: false, .. }");
        std::fs::remove_file(path).unwrap();
    }

    /// Scenario: A private image without a login; a helper that fails. The message says where the credentials came
    /// from, never what they are, and the kind stays the one Docker's answer maps to.
    #[tokio::test]
    async fn a_failed_pull_names_its_credential_source_and_never_a_credential() {
        let dir = tempfile::tempdir().unwrap();
        let image = "localhost:5000/team/app:1";
        let refused = DockerError::DockerStreamError {
            error: "Head \"http://localhost:5000/v2/\": no basic auth credentials".into(),
        };

        let none = auth::lookup(Some(dir.path()), image, auth::HELPER_LIMIT).await;
        let error = pull_failed(image, &refused, &none.source);
        assert_eq!(error.kind, ErrorKind::Other, "{error}");
        assert_eq!(
            error.message,
            "pull localhost:5000/team/app:1: Docker stream error: Head \"http://localhost:5000/v2/\": no basic auth credentials \
             (no credentials for localhost:5000)"
        );

        let auth = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, "e2e-user:pass-s3cret");
        std::fs::write(
            dir.path().join("config.json"),
            format!(r#"{{"auths": {{"localhost:5000": {{"auth": "{auth}"}}}}}}"#),
        )
        .unwrap();
        let found = auth::lookup(Some(dir.path()), image, auth::HELPER_LIMIT).await;
        assert_eq!(found.credentials.as_ref().and_then(|c| c.password.as_deref()), Some("pass-s3cret"));
        let denied = DockerError::DockerStreamError { error: "pull access denied, repository does not exist".into() };
        let error = pull_failed(image, &denied, &found.source);
        assert_eq!(error.kind, ErrorKind::ImageNotFound, "{error}");
        assert!(error.message.ends_with(" (credentials from config.json)"), "{error}");
        for secret in ["e2e-user", "pass-s3cret", auth.as_str()] {
            assert!(!error.message.contains(secret), "{error}");
        }

        let helper = r#"{"credsStore": "cicada-no-such-helper"}"#;
        std::fs::write(dir.path().join("config.json"), helper).unwrap();
        let failing = auth::lookup(Some(dir.path()), image, auth::HELPER_LIMIT).await;
        assert!(failing.credentials.is_none());
        let error = pull_failed(image, &refused, &failing.source);
        assert!(
            error.message.ends_with(" (no credentials: docker-credential-cicada-no-such-helper not found)"),
            "{error}"
        );
    }
}
