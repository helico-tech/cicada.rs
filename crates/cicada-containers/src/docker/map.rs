//! The pure half of the Docker backend: a spec onto Docker's create body, Docker's state onto a status, its errors
//! onto kinds, the secret scrub, the paths and tars of `copy_in` and `make_dirs`, the archive stat, and the frames of a
//! timed log read, Docker's version onto the runtime info, and the pull step of a pull policy. Nothing here talks to
//! the daemon.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, SystemTime};

use bollard::ClientVersion;
use bollard::container::LogOutput;
use bollard::errors::Error as DockerError;
use bollard::models::{
    ContainerCreateBody, ContainerInspectResponse, ContainerState, ContainerStateStatusEnum, EndpointSettings,
    HostConfig, Mount as DockerMount, MountPoint, MountType, NetworkCreateRequest, NetworkInspect, NetworkingConfig,
    ResourcesUlimits, SystemInfo, SystemVersion,
};

use crate::dirs::{Make, Stat};
use crate::paths::{MountTarget, Mounted, place};
use crate::{
    ContainerError, ContainerSpec, ContainerStatus, ContainerSummary, CopyFile, ErrorKind, LogCursor, LogLine,
    LogStream, MountKind, NetworkInfo, NetworkSpec, Networking, OUT_OF_MEMORY, PullPolicy, Resource, RuntimeInfo,
    SECRET_FILES_LOST, Tmpfs,
};

/// The exit code of a process killed by SIGKILL, also for lack of memory.
const KILLED: i64 = 137;

/// How old an end is that Docker no longer changes. Docker is done in far less; the rest is for its clock, which is not
/// this machine's when Docker runs in a VM.
const LONG_PAST: Duration = Duration::from_secs(30);

const API_ISOLATED_NETWORK: ClientVersion = ClientVersion { major_version: 1, minor_version: 48 };
const GATEWAY_MODES: [&str; 2] =
    ["com.docker.network.bridge.gateway_mode_ipv4", "com.docker.network.bridge.gateway_mode_ipv6"];

/// Isolation needs an internal network and a daemon that implements the isolated gateway modes (Docker 28).
pub(super) fn check_network(spec: &NetworkSpec, version: ClientVersion) -> Result<(), ContainerError> {
    spec.check_isolation()?;
    if spec.isolated && version < API_ISOLATED_NETWORK {
        return Err(ContainerError::new(
            ErrorKind::Unsupported,
            format!(
                "ensure network {}: isolated requires Docker 28 (API {API_ISOLATED_NETWORK}), negotiated API {version}",
                spec.name,
            ),
        ));
    }
    Ok(())
}

/// Creates a bridge with isolated gateway modes for both IP families when requested.
pub(super) fn network_request(spec: &NetworkSpec) -> NetworkCreateRequest {
    NetworkCreateRequest {
        name: spec.name.clone(),
        driver: Some("bridge".to_owned()),
        internal: Some(spec.internal),
        options: spec.isolated.then(|| GATEWAY_MODES.map(|key| (key.to_owned(), "isolated".to_owned())).into()),
        labels: Some(hash_map(&spec.labels)),
        ..Default::default()
    }
}

/// The internal and isolated flags of an inspected network. Isolation needs both gateway modes.
pub(super) fn network_flags(network: &NetworkInspect) -> (bool, bool) {
    let isolated = network.options.as_ref().is_some_and(|options| {
        GATEWAY_MODES.iter().all(|&key| options.get(key).is_some_and(|mode| mode == "isolated"))
    });
    (network.internal.unwrap_or(false), isolated)
}

/// The network `name` as [`inspect_network`](crate::ContainerRuntime::inspect_network) reports it from Docker's
/// inspect at the agreed API `version`: `None` when the inspected network's name is not exactly `name`, as Docker
/// matches an id or its prefix too. A daemon below API 1.48 keeps the isolated gateway modes in the options without
/// implementing them, so `isolated` is `false` there: a check fails closed.
pub(super) fn network_info(network: &NetworkInspect, name: &str, version: ClientVersion) -> Option<NetworkInfo> {
    if network.name.as_deref() != Some(name) {
        return None;
    }
    let (internal, isolated) = network_flags(network);
    let labels = network.labels.iter().flatten().map(|(key, value)| (key.clone(), value.clone())).collect();
    Some(NetworkInfo {
        internal,
        isolated: isolated && version >= API_ISOLATED_NETWORK,
        labels,
        ..NetworkInfo::new(name)
    })
}

/// The HTTP status of a refusal by the daemon; `None` for every other error.
pub(super) fn status_code(error: &DockerError) -> Option<u16> {
    match error {
        DockerError::DockerResponseServerError { status_code, .. } => Some(*status_code),
        _ => None,
    }
}

/// The kind of an error of the Docker client: no connection or a timeout is `DaemonUnavailable`, Docker's 409
/// `Conflict` and 400 `InvalidSpec`; everything else, 404 and 500 too, is `Other` (a caller maps an image's 404).
pub(super) fn kind_of(error: &DockerError) -> ErrorKind {
    match error {
        DockerError::IOError { .. }
        | DockerError::HyperResponseError { .. }
        | DockerError::HyperLegacyError { .. }
        | DockerError::RequestTimeoutError
        | DockerError::SocketNotFoundError(_) => ErrorKind::DaemonUnavailable,
        DockerError::DockerResponseServerError { status_code: 409, .. } => ErrorKind::Conflict,
        DockerError::DockerResponseServerError { status_code: 400, .. } => ErrorKind::InvalidSpec,
        _ => ErrorKind::Other,
    }
}

/// Whether a refused remove of a sweep says the `resource` is gone: 404 for every kind, and 409 for a container,
/// which a forced remove gets only when another caller is removing it already. A volume's 409 means in use.
pub(super) fn gone(resource: Resource, error: &DockerError) -> bool {
    match status_code(error) {
        Some(404) => true,
        Some(409) => resource == Resource::Container,
        _ => false,
    }
}

/// Docker's own message: the body of a refusal, or the client's description of any other error.
pub(super) fn message_of(error: &DockerError) -> String {
    match error {
        DockerError::DockerResponseServerError { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// The error of `action` on `name`, as `<action> <name>: <Docker's message>`, with its kind from [`kind_of`].
pub(super) fn fail(action: &str, name: &str, error: &DockerError) -> ContainerError {
    ContainerError::new(kind_of(error), format!("{action} {name}: {}", message_of(error)))
}

/// The error of a network create of `name`: Docker's answer when its address pools are used up is `Conflict`, as no
/// retry helps until a network is removed or the operator widens the pools; every other error is as [`fail`] maps it.
/// Docker 25 and later answer 400 with `all predefined address pools have been fully subnetted`; older ones answered
/// 404 with `could not find an available, non-overlapping IPv4 address pool`.
pub(super) fn create_network_failed(name: &str, error: &DockerError) -> ContainerError {
    let message = message_of(error);
    let used_up = message.contains("fully subnetted") || message.contains("non-overlapping");
    match error {
        DockerError::DockerResponseServerError { .. } if used_up => {
            ContainerError::new(ErrorKind::Conflict, format!("create network {name}: {message}"))
        }
        _ => fail("create network", name, error),
    }
}

/// The error of a log read of `name`: Docker's 501 (a logging driver that does not support reading, such as `none`)
/// is `Unsupported`, as no retry can read that log; every other error is as [`fail`] maps it. Only the status counts:
/// once Docker streams, its errors are text in the log.
pub(super) fn log_read_failed(name: &str, error: &DockerError) -> ContainerError {
    match status_code(error) {
        Some(501) => ContainerError::new(ErrorKind::Unsupported, format!("logs of {name}: {}", message_of(error))),
        _ => fail("logs of", name, error),
    }
}

/// Whether a failed pull says the registry has no such image. The pull stream carries no code, so its text decides.
pub(super) fn image_unknown(error: &DockerError) -> bool {
    if status_code(error) == Some(404) {
        return true;
    }
    let text = match error {
        DockerError::DockerStreamError { error } => error.to_lowercase(),
        DockerError::DockerResponseServerError { message, .. } => message.to_lowercase(),
        _ => return false,
    };
    ["not found", "manifest unknown", "does not exist"].iter().any(|needle| text.contains(needle))
}

/// `message` with every non-empty secret value of `spec` replaced by `***`, the longest first, so a value that holds
/// another is replaced whole.
pub(super) fn scrub(message: &str, spec: &ContainerSpec) -> String {
    let mut secrets: Vec<&str> = spec.secret_env.values().map(String::as_str).filter(|v| !v.is_empty()).collect();
    secrets.sort_by_key(|value| std::cmp::Reverse(value.len()));
    secrets.iter().fold(message.to_owned(), |text, secret| text.replace(secret, "***"))
}

/// The first environment variable name, plain or secret, that Docker cannot take: an empty one, or one with `=`.
pub(super) fn bad_env_name(spec: &ContainerSpec) -> Option<&str> {
    spec.env.keys().chain(spec.secret_env.keys()).map(String::as_str).find(|name| name.is_empty() || name.contains('='))
}

/// What [`create`](crate::ContainerRuntime::create) does about the image of a container it makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PullStep {
    /// Uses the image on the machine.
    Keep,
    /// Pulls the image.
    Pull,
    /// Fails with `ImageNotFound`, contacting no registry.
    Missing,
}

/// Whether `policy` needs to know if the machine has the image: `Always` pulls without looking.
pub(super) fn looks_locally(policy: PullPolicy) -> bool {
    policy != PullPolicy::Always
}

/// The step for `policy` when the machine has the image (`present`) or not; `present` is ignored for `Always`.
pub(super) fn pull_step(policy: PullPolicy, present: bool) -> PullStep {
    match (policy, present) {
        (PullPolicy::Always, _) | (PullPolicy::IfMissing, false) => PullStep::Pull,
        (PullPolicy::IfMissing | PullPolicy::Never, true) => PullStep::Keep,
        (PullPolicy::Never, false) => PullStep::Missing,
    }
}

/// The reference to pull: `image` with `:latest` when it names no tag or digest, as Docker pulls every tag of a bare
/// repository.
pub(super) fn pull_reference(image: &str) -> String {
    let last = image.rsplit('/').next().unwrap_or(image);
    if last.contains(':') || last.contains('@') { image.to_owned() } else { format!("{image}:latest") }
}

fn saturating(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(super) fn hash_map(map: &BTreeMap<String, String>) -> HashMap<String, String> {
    map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// The options of a tmpfs: `size=<bytes>[,mode=<octal>][,uid=<n>][,gid=<n>][,exec]`, each only when set. Docker adds
/// `noexec,nosuid,nodev` unless `exec` is there.
pub(super) fn tmpfs_options(tmpfs: &Tmpfs) -> String {
    let mut options = Vec::new();
    if let Some(size) = tmpfs.size_bytes {
        options.push(format!("size={size}"));
    }
    if let Some(mode) = tmpfs.mode {
        options.push(format!("mode={mode:o}"));
    }
    if let Some(uid) = tmpfs.uid {
        options.push(format!("uid={uid}"));
    }
    if let Some(gid) = tmpfs.gid {
        options.push(format!("gid={gid}"));
    }
    if tmpfs.exec {
        options.push("exec".to_owned());
    }
    options.join(",")
}

/// The body of Docker's create call for `spec`: every field that is set, with the secret environment next to the
/// plain one, and each hardening field that is on.
pub(super) fn create_body(spec: &ContainerSpec) -> ContainerCreateBody {
    let env: Vec<String> = spec.env.iter().chain(&spec.secret_env).map(|(k, v)| format!("{k}={v}")).collect();
    let mounts: Vec<DockerMount> = spec
        .mounts
        .iter()
        .map(|mount| DockerMount {
            typ: Some(match mount.kind {
                MountKind::Volume => MountType::VOLUME,
                MountKind::Bind => MountType::BIND,
            }),
            source: Some(mount.source.clone()),
            target: Some(mount.target.clone()),
            read_only: Some(mount.read_only),
            ..Default::default()
        })
        .collect();
    let (network_mode, networking_config) = match &spec.network {
        Networking::Default => (None, None),
        Networking::None => (Some("none".to_owned()), None),
        Networking::Attach(networks) => match networks.first() {
            None => (Some("none".to_owned()), None),
            Some(first) => {
                let endpoints = networks
                    .iter()
                    .map(|network| {
                        let aliases = (!network.aliases.is_empty()).then(|| network.aliases.clone());
                        (network.name.clone(), EndpointSettings { aliases, ..Default::default() })
                    })
                    .collect();
                (Some(first.name.clone()), Some(NetworkingConfig { endpoints_config: Some(endpoints) }))
            }
        },
    };
    let memory = spec.memory_bytes.map(saturating);
    let host_config = HostConfig {
        nano_cpus: spec.cpu_millis.map(|millis| saturating(millis.saturating_mul(1_000_000))),
        memory,
        memory_swap: memory,
        mounts: (!mounts.is_empty()).then_some(mounts),
        network_mode,
        readonly_rootfs: spec.read_only_root.then_some(true),
        cap_drop: spec.drop_all_capabilities.then(|| vec!["ALL".to_owned()]),
        security_opt: spec.no_new_privileges.then(|| vec!["no-new-privileges".to_owned()]),
        tmpfs: (!spec.tmpfs.is_empty())
            .then(|| spec.tmpfs.iter().map(|t| (t.target.clone(), tmpfs_options(t))).collect()),
        init: spec.init.then_some(true),
        pids_limit: spec.pids_limit.map(saturating),
        sysctls: (!spec.sysctls.is_empty()).then(|| hash_map(&spec.sysctls)),
        ulimits: (!spec.ulimits.is_empty()).then(|| {
            spec.ulimits
                .iter()
                .map(|(name, limit)| ResourcesUlimits {
                    name: Some(name.clone()),
                    soft: Some(limit.soft),
                    hard: Some(limit.hard),
                })
                .collect()
        }),
        runtime: spec.runtime.clone(),
        ..Default::default()
    };
    ContainerCreateBody {
        image: Some(spec.image.clone()),
        entrypoint: spec.entrypoint.clone(),
        cmd: spec.command.clone(),
        working_dir: spec.workdir.clone(),
        user: spec.user.clone(),
        env: (!env.is_empty()).then_some(env),
        labels: (!spec.labels.is_empty()).then(|| hash_map(&spec.labels)),
        host_config: Some(host_config),
        networking_config,
        ..Default::default()
    }
}

/// The script that the entrypoint of a container with secret files runs: it reads `<mode> <len> <path>` lines, each
/// followed by `len` bytes, from stdin, writes each file with its mode, and at the line `end` runs its arguments in
/// its place. A constant: nothing from a caller goes into shell code. The umask `077` holds only in the subshell of
/// `dd`, so the command keeps the image's umask. When stdin ends before the line `end`, it prints its `$0`, which has a
/// random part ([`never_ran_log`]), and exits 1. The command runs through a second `/bin/sh`, whose command line does
/// not have that `$0`: a shell such as bash runs a script without `#!` in its own process, where the script can read
/// the command line of the shell.
pub(super) const SECRET_SCRIPT: &str = r#"fail() { echo "cicada: $1" >&2; exit 1; }
while read -r mode len path; do
  if [ "$mode" = end ]; then exec /bin/sh -c 'exec "$@"' cicada-secret-files "$@"; fi
  (umask 077; dd of="$path" bs=1 count="$len" 2>/dev/null) || fail "cannot write the secret file $path"
  chmod "$mode" "$path" || fail "cannot set the mode of the secret file $path"
done
echo "cicada: the command never ran: $0" >&2
fail "the secret files did not arrive""#;

/// What every version of [`SECRET_SCRIPT`] has before it runs the command.
const SECRET_LOOP: &str = "then exec ";

/// The start of the `$0` of [`SECRET_SCRIPT`]; a random part follows, but not before 0.43.0.
const SECRET_ARGV0: &str = "cicada-secret-files";

/// The wrapper's part of an entrypoint, before the command it runs, with a new random part in its `$0`.
fn secret_wrapper() -> [String; 4] {
    let argv0 = format!("{SECRET_ARGV0}-{}", uuid::Uuid::new_v4().simple());
    ["/bin/sh".to_owned(), "-c".to_owned(), SECRET_SCRIPT.to_owned(), argv0]
}

/// Whether the entrypoint of an inspected container is the wrapper of a container with secret files, also one made by
/// an earlier version, whose script ends otherwise.
pub(super) fn has_secret_wrapper(entrypoint: Option<&[String]>) -> bool {
    let Some([shell, flag, script, argv0, _, ..]) = entrypoint else { return false };
    let reads = SECRET_SCRIPT.split_once(SECRET_LOOP).map_or(SECRET_SCRIPT, |(reads, _)| reads);
    shell == "/bin/sh" && flag == "-c" && script.starts_with(reads) && argv0.starts_with(SECRET_ARGV0)
}

/// What the whole log of a container is if its secret files never arrived.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct NeverRan {
    pub lines: [String; 2],
    /// When it last started, and ended.
    pub started: SystemTime,
    pub finished: SystemTime,
}

/// What the whole log of the inspected container is if its secret files never arrived; `None` when its end or its
/// making cannot show that ([`never_ran`]).
///
/// An init process keeps the whole command line, where a command can read the `$0`, so it must be known that there is
/// none: [`secret_create_body`] says so to Docker, whose daemon can have one by default.
pub(super) fn never_ran_log(info: &ContainerInspectResponse) -> Option<NeverRan> {
    let state = info.state.as_ref()?;
    let ended = status_of(state) == Some(ContainerStatus::Exited { code: 1 });
    let no_init = info.host_config.as_ref().and_then(|host| host.init) == Some(false);
    let entrypoint = info.config.as_ref()?.entrypoint.as_deref();
    if !(ended && no_init && has_secret_wrapper(entrypoint)) {
        return None;
    }
    let argv0 = entrypoint?.get(3)?;
    argv0.strip_prefix(SECRET_ARGV0).filter(|random| random.len() > 1)?;
    let time = |at: &Option<String>| cicada::time::parse_instant(at.as_deref()?).ok().map(SystemTime::from);
    let lines = [format!("cicada: the command never ran: {argv0}"), format!("cicada: {SECRET_FILES_LOST}")];
    Some(NeverRan { lines, started: time(&state.started_at)?, finished: time(&state.finished_at)? })
}

/// Whether `log`, the whole log of a container that exited 1, shows that its command never ran: exactly `lines` on
/// stderr, and written since the container last `started`. The second part of the `$0` in them is random, the shell
/// that knows it is replaced by another program before the command, and it ends when it has printed it. Docker keeps
/// the log of an earlier start, which says nothing about a later one.
pub(super) fn never_ran(log: &[LogLine], lines: &[String; 2], started: SystemTime) -> bool {
    log.len() == lines.len()
        && log.iter().zip(lines).all(|(logged, line)| {
            logged.stream == LogStream::Err && logged.text == *line && SystemTime::from(logged.time) >= started
        })
}

/// Whether the inspected container ran before its last start: Docker keeps the time of the earlier end, and has the
/// year 1 for none.
pub(super) fn ran_before(info: &ContainerInspectResponse) -> bool {
    let finished = info.state.as_ref().and_then(|state| state.finished_at.as_deref()).unwrap_or_default();
    !finished.is_empty() && !finished.starts_with("0001-")
}

/// The body of Docker's create call for `spec` with [`secret_files`](ContainerSpec::secret_files): the body of
/// [`create_body`] with stdin open once, the entrypoint `/bin/sh -c SCRIPT cicada-secret-files-<random> <argv>...` and
/// an empty command, and without an init process unless the spec has one ([`never_ran_log`]). `<argv>` is what Docker
/// would run: the spec's entrypoint or else the image's, then the spec's
/// command, or the image's only when the spec sets no entrypoint. An empty list counts as not set, as in Docker.
/// `InvalidSpec` when `<argv>` is empty.
pub(super) fn secret_create_body(
    spec: &ContainerSpec,
    image_entrypoint: Option<&[String]>,
    image_command: Option<&[String]>,
) -> Result<ContainerCreateBody, ContainerError> {
    let set = |list: Option<&[String]>| list.filter(|l| !l.is_empty()).map(<[String]>::to_vec);
    let spec_entrypoint = set(spec.entrypoint.as_deref());
    let command = match (&spec_entrypoint, set(spec.command.as_deref())) {
        (_, Some(command)) => command,
        (None, None) => set(image_command).unwrap_or_default(),
        (Some(_), None) => Vec::new(),
    };
    let entrypoint = spec_entrypoint.or_else(|| set(image_entrypoint)).unwrap_or_default();
    let argv: Vec<String> = entrypoint.into_iter().chain(command).collect();
    if argv.is_empty() {
        return Err(ContainerError::new(
            ErrorKind::InvalidSpec,
            format!("create {}: secret files need a command, and neither the spec nor the image sets one", spec.name),
        ));
    }
    let mut body = create_body(spec);
    if let Some(host_config) = &mut body.host_config {
        host_config.init = Some(spec.init);
    }
    Ok(ContainerCreateBody {
        entrypoint: Some(secret_wrapper().into_iter().chain(argv).collect()),
        cmd: Some(Vec::new()),
        open_stdin: Some(true),
        stdin_once: Some(true),
        attach_stdin: Some(true),
        ..body
    })
}

/// What [`SECRET_SCRIPT`] reads from stdin for `files` under their cleaned `paths`: per file `<mode in octal> <len>
/// <path>\n` and its bytes, then `end\n`.
pub(super) fn secret_stdin(files: &[CopyFile], paths: &[String]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (file, path) in files.iter().zip(paths) {
        bytes.extend_from_slice(format!("{:o} {} {path}\n", file.mode, file.contents.len()).as_bytes());
        bytes.extend_from_slice(&file.contents);
    }
    bytes.extend_from_slice(b"end\n");
    bytes
}

/// The status of a container from Docker's state; `None` for a state Docker did not report.
pub(super) fn status_of(state: &ContainerState) -> Option<ContainerStatus> {
    use ContainerStateStatusEnum as S;
    let error = state.error.as_deref().filter(|e| !e.is_empty());
    let code = state.exit_code;
    let failed = |reason: &str| ContainerStatus::Failed { code, reason: reason.to_owned() };
    Some(match state.status? {
        S::CREATED => match error {
            Some(reason) if !start_cut_off(state, reason) => failed(reason),
            _ => ContainerStatus::Created,
        },
        S::RUNNING | S::PAUSED | S::RESTARTING | S::STOPPING => ContainerStatus::Running,
        S::EXITED | S::REMOVING => match (state.oom_killed == Some(true), error) {
            (true, _) => failed(OUT_OF_MEMORY),
            (false, Some(reason)) => failed(reason),
            (false, None) => ContainerStatus::Exited { code: code.unwrap_or(-1) },
        },
        S::DEAD => failed(error.unwrap_or("dead")),
        S::EMPTY => return None,
    })
}

/// Whether the created container of `state` has the `error` of a start whose caller went away while Docker made it,
/// such as a node that was killed. Docker gives that start up, so the container never ran, and a second start works.
/// Any other error of a start would come again.
fn start_cut_off(state: &ContainerState, error: &str) -> bool {
    let started = state.started_at.as_deref().is_some_and(|at| !at.is_empty() && !at.starts_with("0001-"));
    !started && error.ends_with("context canceled")
}

/// Whether an inspected container that ended with code 137 may have run out of memory though Docker does not say so,
/// yet: Docker sets `OOMKilled` a moment after the exit. Only one with a memory limit whose end is not
/// [`LONG_PAST`]; an end without a time counts as new.
pub(super) fn may_be_out_of_memory(info: &ContainerInspectResponse, now: SystemTime) -> bool {
    let limited = info.host_config.as_ref().and_then(|h| h.memory).is_some_and(|bytes| bytes > 0);
    let Some(state) = info.state.as_ref().filter(|_| limited) else { return false };
    let finished = state.finished_at.as_deref().and_then(|at| cicada::time::parse_instant(at).ok());
    let long_past = finished.is_some_and(|at| now.duration_since(at.into()).is_ok_and(|age| age >= LONG_PAST));
    status_of(state) == Some(ContainerStatus::Exited { code: KILLED }) && !long_past
}

/// The summary of an inspected container for `list`; `None` when Docker reports no state or an empty status, so
/// `list` leaves it out instead of inventing a status.
pub(super) fn summary(info: &ContainerInspectResponse) -> Option<ContainerSummary> {
    let status = info.state.as_ref().and_then(status_of)?;
    let name = info.name.as_deref().unwrap_or_default().trim_start_matches('/');
    let mut summary = ContainerSummary::new(name, status);
    summary.id = info.id.clone();
    Some(summary)
}

/// The mounts of an inspected, created container: its volume and bind mounts, and its tmpfs targets from `tmpfs` of
/// its host config, as Docker makes a tmpfs mount point only at start.
pub(super) fn mount_targets(mounts: &[MountPoint], tmpfs: Option<&HashMap<String, String>>) -> Vec<MountTarget> {
    let volumes_and_binds =
        mounts.iter().filter(|mount| matches!(mount.typ.as_deref(), Some("volume" | "bind"))).filter_map(|mount| {
            let writable = mount.rw.unwrap_or(true);
            Some(MountTarget::new(mount.destination.as_deref()?, Mounted::Mount { writable }))
        });
    let tmpfs = tmpfs.into_iter().flat_map(HashMap::keys).map(|target| MountTarget::new(target, Mounted::Tmpfs));
    volumes_and_binds.chain(tmpfs).collect()
}

/// One upload of `copy_in`: a tar of files under the directory `dir`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Upload {
    /// The absolute directory Docker extracts the tar into.
    pub dir: String,
    /// The tar.
    pub tar: Vec<u8>,
}

/// The uploads that write `files` into the created container `name`: one tar at `/`, or with a read-only root one
/// per mount target. Refuses, before any write, every path the shared rule refuses (see [`place`]).
pub(super) fn uploads(
    name: &str,
    files: &[CopyFile],
    read_only_root: bool,
    mounts: &[MountTarget],
) -> Result<Vec<Upload>, ContainerError> {
    let invalid = |why: String| ContainerError::new(ErrorKind::InvalidSpec, format!("copy into {name}: {why}"));
    // Per upload directory (as parts), its files with their paths relative to it.
    let mut groups: BTreeMap<Vec<String>, Vec<(String, &CopyFile)>> = BTreeMap::new();
    for file in files {
        let (parts, mount) = place(name, &file.path, read_only_root, mounts)?;
        let dir: Vec<String> = match mount {
            Some(m) if read_only_root => m.parts.clone(),
            _ => Vec::new(),
        };
        let relative = parts[dir.len()..].join("/");
        groups.entry(dir).or_default().push((relative, file));
    }
    groups
        .into_iter()
        .map(|(dir, files)| {
            let tar = tar_of(&files).map_err(|e| invalid(format!("cannot build the tar: {e}")))?;
            Ok(Upload { dir: format!("/{}", dir.join("/")), tar })
        })
        .collect()
}

/// The bit of Go's `os.FileMode` that Docker's archive stat sets for a folder (`ModeDir`).
const GO_MODE_DIR: u32 = 1 << 31;
/// The bit of Go's `os.FileMode` that Docker's archive stat sets for a symbolic link (`ModeSymlink`).
const GO_MODE_SYMLINK: u32 = 1 << 27;

/// What Docker's archive stat says of a path, from its Go file mode and link target: a folder, a link to
/// `link_target`, or anything else. The stat does not follow a link at the path's last part.
pub(super) fn stat_of(file_mode: u32, link_target: &str) -> Stat {
    if file_mode & GO_MODE_DIR != 0 {
        Stat::Folder
    } else if file_mode & GO_MODE_SYMLINK != 0 {
        Stat::Link(link_target.to_owned())
    } else {
        Stat::Other
    }
}

/// The uploads that make the folders of `made`, in its order (parents first): one tar of folder entries at `/`, or
/// with a read-only root one per mount, each folder named by its path relative to the upload's directory.
pub(super) fn dir_uploads(name: &str, made: &[Make]) -> Result<Vec<Upload>, ContainerError> {
    let mut groups: BTreeMap<Vec<String>, Vec<(String, u32)>> = BTreeMap::new();
    for make in made {
        let dir = make.mount.clone().unwrap_or_default();
        let relative = make.parts[dir.len()..].join("/");
        groups.entry(dir).or_default().push((relative, make.mode));
    }
    groups
        .into_iter()
        .map(|(dir, dirs)| {
            let tar = dir_tar(&dirs).map_err(|e| {
                ContainerError::new(
                    ErrorKind::InvalidSpec,
                    format!("make folders in {name}: cannot build the tar: {e}"),
                )
            })?;
            Ok(Upload { dir: format!("/{}", dir.join("/")), tar })
        })
        .collect()
}

/// A tar of folder entries under their relative paths: each with its mode, owned by uid and gid 0, with mtime 0.
fn dir_tar(dirs: &[(String, u32)]) -> std::io::Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::new());
    for (path, mode) in dirs {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_size(0);
        header.set_mode(*mode);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        builder.append_data(&mut header, format!("{path}/"), std::io::empty())?;
    }
    builder.into_inner()
}

/// A tar of `files` under their relative paths: each with its mode, owned by uid and gid 0, with mtime 0.
fn tar_of(files: &[(String, &CopyFile)]) -> std::io::Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::new());
    for (path, file) in files {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(file.contents.len() as u64);
        header.set_mode(file.mode);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        builder.append_data(&mut header, path, file.contents.as_slice())?;
    }
    builder.into_inner()
}

/// Docker's `since` for a read from `cursor` (0, the start, for `None`): bollard takes an `i32`, so a second after
/// January 2038 fails with `Other` rather than read from the wrong time.
pub(super) fn since(name: &str, cursor: Option<LogCursor>) -> Result<i32, ContainerError> {
    let second = cursor.map_or(0, LogCursor::second);
    i32::try_from(second).map_err(|_| {
        ContainerError::new(
            ErrorKind::Other,
            format!("logs of {name}: the cursor's second {second} does not fit Docker's 32-bit `since`"),
        )
    })
}

/// One frame of a log read with `timestamps=true`, which is one log entry: an RFC 3339 time, a space and the text,
/// with a newline unless Docker split the line at 16 KiB. The text is lossy UTF-8 without the newline; stderr is
/// [`LogStream::Err`], anything else (stdout, or the one stream of a TTY) [`LogStream::Out`]. A frame that does not
/// start with a time fails with `Other`.
pub(super) fn log_line(name: &str, frame: LogOutput) -> Result<LogLine, ContainerError> {
    let (stream, message) = match frame {
        LogOutput::StdErr { message } => (LogStream::Err, message),
        LogOutput::StdOut { message } | LogOutput::StdIn { message } | LogOutput::Console { message } => {
            (LogStream::Out, message)
        }
    };
    let bytes = message.strip_suffix(b"\n").unwrap_or(&message[..]);
    let time = bytes
        .iter()
        .position(|b| *b == b' ')
        .and_then(|space| Some((std::str::from_utf8(&bytes[..space]).ok()?, space)))
        .and_then(|(time, space)| Some((cicada::time::parse_instant(time).ok()?, space)));
    let Some((time, space)) = time else {
        let start = String::from_utf8_lossy(&bytes[..bytes.len().min(40)]).into_owned();
        return Err(ContainerError::new(
            ErrorKind::Other,
            format!("logs of {name}: Docker sent a log frame without a time: {start:?}"),
        ));
    };
    Ok(LogLine::new(time, stream, String::from_utf8_lossy(&bytes[space + 1..])))
}

/// The `Arch` and `Os` of Docker's `/version`, as they are, and the `ID` of its `/info`; a missing or empty `Arch` or
/// `Os` is `Other`, a missing or empty `ID` is no id.
pub(super) fn runtime_info(version: &SystemVersion, system: &SystemInfo) -> Result<RuntimeInfo, ContainerError> {
    let field = |value: &Option<String>, name: &str| match value.as_deref() {
        Some(value) if !value.is_empty() => Ok(value.to_owned()),
        _ => Err(ContainerError::new(ErrorKind::Other, format!("docker /version gave no {name}"))),
    };
    let info = RuntimeInfo::new(field(&version.arch, "Arch")?, field(&version.os, "Os")?);
    Ok(match system.id.as_deref() {
        Some(id) if !id.is_empty() => info.with_id(id),
        _ => info,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mount, NetworkAttachment, Ulimit};

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The command the wrapper of `spec` runs, after the script and its `$0`, with the image's `entrypoint` and `cmd`.
    fn wrapped(spec: &ContainerSpec, entrypoint: &[&str], cmd: &[&str]) -> Result<Vec<String>, ContainerError> {
        let (entrypoint, cmd) = (strings(entrypoint), strings(cmd));
        let body = secret_create_body(spec, Some(&entrypoint), Some(&cmd))?;
        let full = body.entrypoint.unwrap();
        assert_eq!(full[..3], secret_wrapper()[..3]);
        assert!(full[3].starts_with("cicada-secret-files-") && full[3] != secret_wrapper()[3], "{full:?}");
        assert!(has_secret_wrapper(Some(&full)));
        assert_eq!(body.cmd, Some(vec![]), "an empty command: the image's would follow the wrapper");
        assert_eq!((body.open_stdin, body.stdin_once, body.attach_stdin), (Some(true), Some(true), Some(true)));
        Ok(full[4..].to_vec())
    }

    /// Scenarios: The image's command is kept; Nothing to run.
    #[test]
    fn the_wrapper_runs_what_docker_would_run() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.secret_files = true;
        let image_ep = ["/entry", "-x"];
        let image_cmd = ["serve", "--port=1"];
        assert_eq!(wrapped(&spec, &image_ep, &image_cmd).unwrap(), ["/entry", "-x", "serve", "--port=1"]);
        assert_eq!(wrapped(&spec, &[], &image_cmd).unwrap(), ["serve", "--port=1"]);

        spec.command = Some(strings(&["run", "job"]));
        assert_eq!(wrapped(&spec, &image_ep, &image_cmd).unwrap(), ["/entry", "-x", "run", "job"]);

        spec.entrypoint = Some(strings(&["/bin/job"]));
        assert_eq!(wrapped(&spec, &image_ep, &image_cmd).unwrap(), ["/bin/job", "run", "job"]);
        spec.command = None;
        assert_eq!(
            wrapped(&spec, &image_ep, &image_cmd).unwrap(),
            ["/bin/job"],
            "no image command after an entrypoint"
        );
        spec.command = Some(vec![]);
        assert_eq!(wrapped(&spec, &image_ep, &image_cmd).unwrap(), ["/bin/job"]);

        spec.entrypoint = Some(vec![]);
        spec.command = None;
        assert_eq!(
            wrapped(&spec, &image_ep, &image_cmd).unwrap(),
            ["/entry", "-x", "serve", "--port=1"],
            "empty is not set"
        );
        assert_eq!(secret_create_body(&spec, None, Some(&strings(&["sh"]))).unwrap().entrypoint.unwrap()[4..], ["sh"]);

        for (entrypoint, cmd) in [(None, None), (Some(vec![]), Some(vec![]))] {
            let error = secret_create_body(&spec, entrypoint.as_deref(), cmd.as_deref()).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidSpec);
            assert!(error.message.starts_with("create job-1: "), "{error}");
        }
    }

    #[test]
    fn the_secret_body_keeps_the_rest_of_the_spec() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.secret_files = true;
        spec.command = Some(strings(&["cat", "/run/secrets/key"]));
        spec.user = Some("1000:1000".into());
        spec.read_only_root = true;
        spec.tmpfs.push(Tmpfs { uid: Some(1000), ..Tmpfs::new("/run/secrets") });
        let body = secret_create_body(&spec, None, None).unwrap();
        let plain = create_body(&spec);
        let host_config = HostConfig { init: Some(false), ..plain.host_config.unwrap() };
        assert_eq!((body.image, body.user, body.host_config), (plain.image, plain.user, Some(host_config)));
        spec.init = true;
        assert_eq!(secret_create_body(&spec, None, None).unwrap().host_config.unwrap().init, Some(true));
        assert_eq!((plain.open_stdin, plain.entrypoint), (None, None), "a plain body has no stdin and no wrapper");
    }

    #[test]
    fn only_the_wrapper_with_a_command_is_the_wrapper() {
        let full: Vec<String> = secret_wrapper().into_iter().chain(["true".to_owned()]).collect();
        assert!(has_secret_wrapper(Some(&full)));
        assert!(!has_secret_wrapper(Some(&full[..4])));
        assert!(!has_secret_wrapper(None));
        let mut other = full.clone();
        other[2] = "echo hi".into();
        assert!(!has_secret_wrapper(Some(&other)));
        assert!(!has_secret_wrapper(Some(&strings(&["/bin/sh", "-c", "echo hi", "x", "y"]))));

        assert!(has_secret_wrapper(Some(&older())), "a container that an older version made still gets its files");
    }

    /// The entrypoint of a container that 0.42.1 made, whose `$0` has no random part.
    fn older() -> Vec<String> {
        let script = SECRET_SCRIPT
            .replace("echo \"cicada: the command never ran: $0\" >&2\n", "")
            .replace(r#"exec /bin/sh -c 'exec "$@"' cicada-secret-files "$@""#, r#"exec "$@""#);
        assert!(script.contains(r#"then exec "$@"; fi"#) && !script.contains("$0"), "{script}");
        vec!["/bin/sh".into(), "-c".into(), script, "cicada-secret-files".into(), "true".into()]
    }

    /// An inspected container of `entrypoint` that ended with `code`, with an init process or not.
    fn ended(entrypoint: Vec<String>, code: i64, init: Option<bool>) -> ContainerInspectResponse {
        ContainerInspectResponse {
            state: Some(ContainerState {
                status: Some(ContainerStateStatusEnum::EXITED),
                exit_code: Some(code),
                started_at: Some("2026-12-27T10:00:00.5Z".into()),
                finished_at: Some("2026-12-27T10:00:01Z".into()),
                ..Default::default()
            }),
            config: Some(bollard::models::ContainerConfig { entrypoint: Some(entrypoint), ..Default::default() }),
            host_config: Some(HostConfig { init, ..Default::default() }),
            ..Default::default()
        }
    }

    /// Only the wrapper knows the log that shows that the command never ran, and only of a container where no other
    /// process can read it. Every other end stays the command's own.
    #[test]
    fn the_log_of_a_command_that_never_ran_is_known_only_when_it_is_proof() {
        let full: Vec<String> = secret_wrapper().into_iter().chain(["true".to_owned()]).collect();
        let instant = |at: &str| SystemTime::from(cicada::time::parse_instant(at).unwrap());
        let lines = [format!("cicada: the command never ran: {}", full[3]), format!("cicada: {SECRET_FILES_LOST}")];
        let (started, finished) = (instant("2026-12-27T10:00:00.5Z"), instant("2026-12-27T10:00:01Z"));
        let expected = NeverRan { lines: lines.clone(), started, finished };
        assert_eq!(never_ran_log(&ended(full.clone(), 1, Some(false))), Some(expected));
        assert_eq!(never_ran_log(&ended(full.clone(), 0, Some(false))), None, "another code");
        assert_eq!(never_ran_log(&ended(full.clone(), 1, Some(true))), None, "an init process shows the `$0`");
        assert_eq!(never_ran_log(&ended(full, 1, None)), None, "the daemon may add an init process");
        assert_eq!(never_ran_log(&ended(older(), 1, Some(false))), None, "nothing random in it");
        assert_eq!(never_ran_log(&ended(strings(&["false"]), 1, Some(false))), None, "no wrapper");

        let line = |at: &str, stream, text: &str| LogLine::new(cicada::time::parse_instant(at).unwrap(), stream, text);
        let said = |at: &str| lines.clone().map(|text| line(at, LogStream::Err, &text)).to_vec();
        let proof = said("2026-12-27T10:00:00.6Z");
        assert!(never_ran(&proof, &lines, started));
        assert!(!never_ran(&[], &lines, started), "a silent command");
        assert!(!never_ran(&proof[..1], &lines, started), "a part");
        assert!(!never_ran(&said("2026-12-27T10:00:00.4Z"), &lines, started), "an earlier start wrote it");
        let twice = [said("2026-12-27T10:00:00.4Z"), proof.clone()].concat();
        assert!(!never_ran(&twice, &lines, started), "more than the last start wrote");
        let out = lines.clone().map(|text| line("2026-12-27T10:00:00.6Z", LogStream::Out, &text));
        assert!(!never_ran(&out, &lines, started), "on stdout");
    }

    /// Docker keeps the time of the end when it starts a container again.
    #[test]
    fn a_container_that_ran_before_its_last_start_is_known_by_its_earlier_end() {
        let finished = |at: Option<&str>| {
            let state = ContainerState { finished_at: at.map(str::to_owned), ..Default::default() };
            ran_before(&ContainerInspectResponse { state: Some(state), ..Default::default() })
        };
        assert!(finished(Some("2026-12-27T10:00:01Z")));
        assert!(!finished(Some("0001-01-01T00:00:00Z")) && !finished(Some("")) && !finished(None));
    }

    #[test]
    fn the_stdin_of_two_files_is_their_lines_and_bytes_then_end() {
        let files = [
            CopyFile { mode: 0o400, ..CopyFile::new("/run/secrets/./key", "s3cret") },
            CopyFile { mode: 0o440, ..CopyFile::new("/run/secrets/token", "a\nb c\n") },
        ];
        let paths = strings(&["/run/secrets/key", "/run/secrets/token"]);
        assert_eq!(
            secret_stdin(&files, &paths),
            b"400 6 /run/secrets/key\ns3cret440 6 /run/secrets/token\na\nb c\nend\n".to_vec()
        );
        assert_eq!(secret_stdin(&[], &[]), b"end\n".to_vec());
    }

    #[test]
    fn the_script_is_the_designed_one() {
        assert!(SECRET_SCRIPT.starts_with("fail() {"));
        assert!(!SECRET_SCRIPT.lines().any(|line| line.trim_start().starts_with("umask")));
        // Through a shell of its own, so that the `$0` of this one is gone before the command runs, also in bash.
        let exec = r#"if [ "$mode" = end ]; then exec /bin/sh -c 'exec "$@"' cicada-secret-files "$@"; fi"#;
        assert!(SECRET_SCRIPT.contains(exec));
        assert!(SECRET_SCRIPT.contains(r#"(umask 077; dd of="$path" bs=1 count="$len" 2>/dev/null) || fail"#));
        assert!(SECRET_SCRIPT.ends_with(r#"fail "the secret files did not arrive""#));
    }

    #[test]
    fn isolated_networks_require_internal_and_api_1_48() {
        let api_1_44 = ClientVersion { major_version: 1, minor_version: 44 };
        let api_1_47 = ClientVersion { major_version: 1, minor_version: 47 };
        let api_1_48 = ClientVersion { major_version: 1, minor_version: 48 };
        let mut spec = NetworkSpec::new("net");
        check_network(&spec, api_1_44).unwrap();
        spec.isolated = true;
        assert_eq!(check_network(&spec, api_1_47).unwrap_err().kind, ErrorKind::InvalidSpec);
        assert_eq!(check_network(&spec, api_1_48).unwrap_err().kind, ErrorKind::InvalidSpec);
        spec.internal = true;
        let error = check_network(&spec, api_1_47).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert!(error.message.contains("Docker 28") && error.message.contains("negotiated API 1.47"), "{error}");
        check_network(&spec, api_1_48).unwrap();
    }

    #[test]
    fn an_isolated_bridge_request_sets_both_gateway_modes() {
        let mut spec = NetworkSpec::new("net");
        spec.internal = true;
        spec.labels.insert("run".into(), "test".into());
        assert_eq!(network_request(&spec).options, None);
        spec.isolated = true;
        let request = network_request(&spec);
        assert_eq!(request.name, "net");
        assert_eq!(request.driver.as_deref(), Some("bridge"));
        assert_eq!(request.internal, Some(true));
        assert_eq!(request.labels, Some(HashMap::from([("run".into(), "test".into())])));
        assert_eq!(
            request.options,
            Some(HashMap::from([
                ("com.docker.network.bridge.gateway_mode_ipv4".into(), "isolated".into()),
                ("com.docker.network.bridge.gateway_mode_ipv6".into(), "isolated".into()),
            ])),
        );
    }

    #[test]
    fn an_inspected_network_needs_both_isolated_gateway_modes() {
        let mut network = NetworkInspect::default();
        assert_eq!(network_flags(&network), (false, false));
        network.internal = Some(true);
        assert_eq!(network_flags(&network), (true, false));
        let [ipv4, ipv6] = GATEWAY_MODES;
        for key in [ipv4, ipv6] {
            network.options = Some(HashMap::from([(key.into(), "isolated".into())]));
            assert_eq!(network_flags(&network), (true, false));
        }
        network.options = Some(HashMap::from([(ipv4.into(), "isolated".into()), (ipv6.into(), "nat".into())]));
        assert_eq!(network_flags(&network), (true, false));
        network.options.as_mut().unwrap().insert(ipv6.into(), "isolated".into());
        assert_eq!(network_flags(&network), (true, true));
    }

    fn isolated_network(name: &str) -> NetworkInspect {
        NetworkInspect {
            name: Some(name.into()),
            id: Some("4f1c2a9b7e".into()),
            internal: Some(true),
            options: Some(GATEWAY_MODES.map(|key| (key.to_owned(), "isolated".to_owned())).into()),
            labels: Some(HashMap::from([("work".into(), "w1".into())])),
            ..Default::default()
        }
    }

    /// Scenario: A name that is an id prefix.
    #[test]
    fn an_inspected_network_whose_name_differs_is_missing() {
        let api_1_48 = ClientVersion { major_version: 1, minor_version: 48 };
        let network = isolated_network("net-w1");
        for asked in ["4f1c2a9b7e", "4f1c", "net-w", "net-w1 ", "NET-W1"] {
            assert_eq!(network_info(&network, asked, api_1_48), None, "{asked}");
        }
        assert_eq!(network_info(&NetworkInspect::default(), "net-w1", api_1_48), None, "no name");
        assert!(network_info(&network, "net-w1", api_1_48).is_some());
    }

    #[test]
    fn an_inspected_network_reports_its_flags_and_labels() {
        let api_1_48 = ClientVersion { major_version: 1, minor_version: 48 };
        let info = network_info(&isolated_network("net-w1"), "net-w1", api_1_48).unwrap();
        assert_eq!((info.name.as_str(), info.internal, info.isolated), ("net-w1", true, true));
        assert_eq!(info.labels, BTreeMap::from([("work".into(), "w1".into())]));
        let api_1_49 = ClientVersion { major_version: 1, minor_version: 49 };
        assert!(network_info(&isolated_network("net-w1"), "net-w1", api_1_49).unwrap().isolated);
    }

    /// Scenario: An old daemon.
    #[test]
    fn an_old_daemon_reports_no_isolated_network() {
        let api_1_47 = ClientVersion { major_version: 1, minor_version: 47 };
        let info = network_info(&isolated_network("net-w1"), "net-w1", api_1_47).unwrap();
        assert_eq!((info.internal, info.isolated), (true, false));
        assert_eq!(info.labels.len(), 1, "the labels stay");
    }

    #[test]
    fn a_network_without_options_or_labels_reports_both_flags_false() {
        let api_1_48 = ClientVersion { major_version: 1, minor_version: 48 };
        let network = NetworkInspect { name: Some("plain".into()), ..Default::default() };
        assert_eq!(network_info(&network, "plain", api_1_48), Some(NetworkInfo::new("plain")));
        let network = NetworkInspect { labels: Some(HashMap::new()), options: Some(HashMap::new()), ..network };
        assert_eq!(network_info(&network, "plain", api_1_48), Some(NetworkInfo::new("plain")));
    }

    fn server(status_code: u16, message: &str) -> DockerError {
        DockerError::DockerResponseServerError { status_code, message: message.into() }
    }

    fn frame(stderr: bool, bytes: &[u8]) -> LogOutput {
        let message = bytes.to_vec().into();
        if stderr { LogOutput::StdErr { message } } else { LogOutput::StdOut { message } }
    }

    #[test]
    fn a_log_frame_gives_its_time_stream_and_text() {
        let line = log_line("job-1", frame(false, b"2026-11-24T10:00:01.123456789Z hello world\n")).unwrap();
        assert_eq!(line.time, cicada::time::parse_instant("2026-11-24T10:00:01.123456789Z").unwrap());
        assert_eq!(line.time.timestamp_subsec_nanos(), 123_456_789);
        assert_eq!((line.stream, line.text.as_str()), (LogStream::Out, "hello world"));
        let line = log_line("job-1", frame(true, b"2026-11-24T10:00:01Z  two spaces\n")).unwrap();
        assert_eq!((line.stream, line.text.as_str()), (LogStream::Err, " two spaces"));
        // A part of a line Docker split at 16 KiB has no newline; an empty line keeps its space.
        assert_eq!(log_line("job-1", frame(false, b"2026-11-24T10:00:01Z part")).unwrap().text, "part");
        assert_eq!(log_line("job-1", frame(false, b"2026-11-24T10:00:01Z \n")).unwrap().text, "");
        let console = LogOutput::Console { message: b"2026-11-24T10:00:01Z tty\n".to_vec().into() };
        assert_eq!(log_line("job-1", console).unwrap().stream, LogStream::Out);
    }

    #[test]
    fn a_byte_that_is_not_utf8_becomes_the_replacement_character() {
        let line = log_line("job-1", frame(false, b"2026-11-24T10:00:01Z \xff\n")).unwrap();
        assert_eq!(line.text, "\u{fffd}");
    }

    #[test]
    fn a_log_frame_without_a_time_is_other() {
        for bytes in [&b"hello world\n"[..], b"", b"2026-11-24T10:00:01Z", b"\xff\xfe x\n", b"2026-13-01T00:00:00Z x"] {
            let error = log_line("job-1", frame(false, bytes)).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Other, "{bytes:?}");
            assert!(error.message.starts_with("logs of job-1: "), "{error}");
        }
    }

    #[test]
    fn since_is_the_cursor_second_and_refuses_one_past_2038() {
        assert_eq!(since("job-1", None).unwrap(), 0);
        assert_eq!(since("job-1", Some("1764000000:3".parse().unwrap())).unwrap(), 1_764_000_000);
        assert_eq!(since("job-1", Some("2147483647:0".parse().unwrap())).unwrap(), i32::MAX);
        assert_eq!(since("job-1", Some(LogCursor::new_start())).unwrap(), 0, "the first line");
        let error = since("job-1", Some("2147483648:0".parse().unwrap())).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Other, "{error}");
    }

    #[test]
    fn a_full_spec_reaches_every_field_of_the_create_body() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.entrypoint = Some(vec!["/bin/sh".into(), "-c".into()]);
        spec.command = Some(vec!["echo hi".into()]);
        spec.workdir = Some("/work".into());
        spec.user = Some("1000:1000".into());
        spec.env.insert("PLAIN".into(), "1".into());
        spec.secret_env.insert("TOKEN".into(), "s3cret".into());
        spec.labels.insert("run".into(), "r1".into());
        spec.cpu_millis = Some(1500);
        spec.memory_bytes = Some(64 << 20);
        let mut readonly = Mount::new(MountKind::Bind, "/srv/in", "/in");
        readonly.read_only = true;
        spec.mounts = vec![Mount::new(MountKind::Volume, "work", "/work"), readonly];
        let mut db = NetworkAttachment::new("db-net");
        db.aliases = vec!["db".into()];
        spec.network = Networking::Attach(vec![NetworkAttachment::new("front"), db]);
        spec.read_only_root = true;
        spec.drop_all_capabilities = true;
        spec.no_new_privileges = true;
        let mut tmp = Tmpfs::new("/tmp");
        tmp.size_bytes = Some(1 << 20);
        tmp.mode = Some(0o1777);
        tmp.uid = Some(1000);
        tmp.gid = Some(1000);
        tmp.exec = true;
        spec.tmpfs = vec![tmp, Tmpfs::new("/run")];
        spec.init = true;
        spec.pids_limit = Some(256);

        let body = create_body(&spec);
        assert_eq!(body.image.as_deref(), Some("alpine:3"));
        assert_eq!(body.entrypoint, Some(vec!["/bin/sh".to_owned(), "-c".to_owned()]));
        assert_eq!(body.cmd, Some(vec!["echo hi".to_owned()]));
        assert_eq!((body.working_dir.as_deref(), body.user.as_deref()), (Some("/work"), Some("1000:1000")));
        assert_eq!(body.env, Some(vec!["PLAIN=1".to_owned(), "TOKEN=s3cret".to_owned()]));
        assert_eq!(body.labels, Some(HashMap::from([("run".to_owned(), "r1".to_owned())])));
        let host = body.host_config.unwrap();
        assert_eq!(host.nano_cpus, Some(1_500_000_000));
        assert_eq!((host.memory, host.memory_swap), (Some(64 << 20), Some(64 << 20)), "no swap beyond the limit");
        let mounts = host.mounts.unwrap();
        assert_eq!(mounts.len(), 2);
        assert_eq!(
            (mounts[0].typ, mounts[0].source.as_deref(), mounts[0].target.as_deref(), mounts[0].read_only),
            (Some(MountType::VOLUME), Some("work"), Some("/work"), Some(false))
        );
        assert_eq!((mounts[1].typ, mounts[1].read_only), (Some(MountType::BIND), Some(true)));
        assert_eq!(host.binds, None, "typed mounts, not bind strings");
        assert_eq!(host.network_mode.as_deref(), Some("front"));
        let endpoints = body.networking_config.unwrap().endpoints_config.unwrap();
        assert_eq!(endpoints.len(), 2);
        assert_eq!(endpoints["front"].aliases, None);
        assert_eq!(endpoints["db-net"].aliases, Some(vec!["db".to_owned()]));
        assert_eq!(host.readonly_rootfs, Some(true));
        assert_eq!(host.cap_drop, Some(vec!["ALL".to_owned()]));
        assert_eq!(host.security_opt, Some(vec!["no-new-privileges".to_owned()]));
        let tmpfs = host.tmpfs.unwrap();
        assert_eq!(tmpfs["/tmp"], "size=1048576,mode=1777,uid=1000,gid=1000,exec");
        assert_eq!(tmpfs["/run"], "");
        assert_eq!((host.init, host.pids_limit), (Some(true), Some(256)));
        assert_eq!(host.sysctls, None, "no sysctls, no map");
        assert_eq!(host.ulimits, None, "no ulimits, no list");
    }

    #[test]
    fn the_sysctls_of_a_spec_are_the_host_configs_sysctls() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.sysctls.insert("net.ipv4.ip_forward".into(), "0".into());
        spec.sysctls.insert("net.ipv4.ip_local_port_range".into(), "40000 50000".into());
        let host = create_body(&spec).host_config.unwrap();
        let expected = [("net.ipv4.ip_forward", "0"), ("net.ipv4.ip_local_port_range", "40000 50000")];
        assert_eq!(host.sysctls, Some(expected.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect()));
    }

    #[test]
    fn the_runtime_of_a_spec_is_the_host_configs_runtime() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        assert_eq!(create_body(&spec).host_config.unwrap().runtime, None, "the daemon's default");
        spec.runtime = Some("runsc".into());
        assert_eq!(create_body(&spec).host_config.unwrap().runtime.as_deref(), Some("runsc"));
    }

    #[test]
    fn a_malformed_runtime_is_refused_before_the_body_is_made() {
        for name in ["run sc", "runsc.v1"] {
            let mut spec = ContainerSpec::new("job-1", "alpine:3");
            spec.runtime = Some(name.into());
            let error = spec.check_runtime().unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidSpec, "{name}");
        }
    }

    #[test]
    fn docker_refusing_an_unknown_runtime_is_an_invalid_spec() {
        let error = DockerError::DockerResponseServerError {
            status_code: 400,
            message: "unknown or invalid runtime name: cicada-no-such-runtime".into(),
        };
        let error = fail("create", "job-1", &error);
        assert_eq!(error.kind, ErrorKind::InvalidSpec);
        assert_eq!(error.message, "create job-1: unknown or invalid runtime name: cicada-no-such-runtime");
    }

    #[test]
    fn the_ulimits_of_a_spec_are_the_host_configs_ulimits_in_name_order() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.ulimits.insert("nofile".into(), Ulimit::new(1024, 4096));
        spec.ulimits.insert("core".into(), Ulimit::new(0, 0));
        let host = create_body(&spec).host_config.unwrap();
        let limit = |name: &str, soft, hard| ResourcesUlimits {
            name: Some(name.to_owned()),
            soft: Some(soft),
            hard: Some(hard),
        };
        assert_eq!(host.ulimits, Some(vec![limit("core", 0, 0), limit("nofile", 1024, 4096)]));
    }

    #[test]
    fn the_pull_policy_decides_the_pull_step() {
        assert!(looks_locally(PullPolicy::IfMissing) && looks_locally(PullPolicy::Never));
        assert!(!looks_locally(PullPolicy::Always), "always pulls without looking");
        assert_eq!(pull_step(PullPolicy::IfMissing, true), PullStep::Keep);
        assert_eq!(pull_step(PullPolicy::IfMissing, false), PullStep::Pull);
        assert_eq!(pull_step(PullPolicy::Never, true), PullStep::Keep);
        assert_eq!(pull_step(PullPolicy::Never, false), PullStep::Missing, "no registry contacted");
        assert_eq!(pull_step(PullPolicy::Always, true), PullStep::Pull);
        assert_eq!(pull_step(PullPolicy::Always, false), PullStep::Pull);
    }

    #[test]
    fn a_plain_spec_sets_nothing_but_its_image() {
        let body = create_body(&ContainerSpec::new("job-1", "alpine:3"));
        assert_eq!((body.entrypoint, body.cmd, body.env, body.labels), (None, None, None, None));
        assert_eq!(body.networking_config, None);
        assert_eq!(body.host_config, Some(HostConfig::default()), "no limit, no hardening, the default network");
    }

    #[test]
    fn networking_none_and_an_empty_attach_join_no_network() {
        for network in [Networking::None, Networking::Attach(Vec::new())] {
            let mut spec = ContainerSpec::new("job-1", "alpine:3");
            spec.network = network;
            let body = create_body(&spec);
            assert_eq!(body.host_config.unwrap().network_mode.as_deref(), Some("none"));
            assert_eq!(body.networking_config, None);
        }
    }

    fn state(status: ContainerStateStatusEnum) -> ContainerState {
        ContainerState { status: Some(status), exit_code: Some(0), ..Default::default() }
    }

    #[test]
    fn docker_states_map_onto_statuses() {
        use ContainerStateStatusEnum as S;
        assert_eq!(status_of(&state(S::CREATED)), Some(ContainerStatus::Created));
        for running in [S::RUNNING, S::PAUSED, S::RESTARTING, S::STOPPING] {
            assert_eq!(status_of(&state(running)), Some(ContainerStatus::Running), "{running:?}");
        }
        for exited in [S::EXITED, S::REMOVING] {
            let three = ContainerState { exit_code: Some(3), ..state(exited) };
            assert_eq!(status_of(&three), Some(ContainerStatus::Exited { code: 3 }), "{exited:?}");
        }
        let oom = ContainerState { oom_killed: Some(true), exit_code: Some(137), ..state(S::EXITED) };
        assert_eq!(status_of(&oom), Some(ContainerStatus::Failed { code: Some(137), reason: OUT_OF_MEMORY.into() }));
        assert_eq!(OUT_OF_MEMORY, "out of memory", "the text Docker's backend gave before the constant");
        let error = ContainerState { error: Some("lost".into()), exit_code: Some(1), ..state(S::EXITED) };
        assert_eq!(status_of(&error), Some(ContainerStatus::Failed { code: Some(1), reason: "lost".into() }));
        let empty_error = ContainerState { error: Some(String::new()), ..state(S::EXITED) };
        assert_eq!(status_of(&empty_error), Some(ContainerStatus::Exited { code: 0 }));
        // Docker 29 on a start whose caller went away: the container never ran, and a second start works.
        let cut_off = ContainerState {
            error: Some("Canceled: context canceled".into()),
            exit_code: Some(128),
            started_at: Some("0001-01-01T00:00:00Z".into()),
            ..state(S::CREATED)
        };
        assert_eq!(status_of(&cut_off), Some(ContainerStatus::Created));
        let started = ContainerState { started_at: Some("2026-12-27T10:00:00Z".into()), ..cut_off.clone() };
        for other in [started, ContainerState { status: Some(S::EXITED), ..cut_off }] {
            let failed = ContainerStatus::Failed { code: Some(128), reason: "Canceled: context canceled".into() };
            assert_eq!(status_of(&other), Some(failed), "{other:?}");
        }
        for error in ["driver failed programming external connectivity: port is already allocated", "bad mount"] {
            let refused = ContainerState { error: Some(error.into()), exit_code: Some(128), ..state(S::CREATED) };
            assert_eq!(
                status_of(&refused),
                Some(ContainerStatus::Failed { code: Some(128), reason: error.into() }),
                "tried again, it fails again"
            );
        }
        let refused =
            ContainerState { error: Some("exec: nope: not found".into()), exit_code: Some(127), ..state(S::CREATED) };
        assert_eq!(
            status_of(&refused),
            Some(ContainerStatus::Failed { code: Some(127), reason: "exec: nope: not found".into() })
        );
        assert_eq!(status_of(&state(S::DEAD)), Some(ContainerStatus::Failed { code: Some(0), reason: "dead".into() }));
        assert_eq!(status_of(&state(S::EMPTY)), None);
        assert_eq!(status_of(&ContainerState::default()), None);
    }

    #[test]
    fn list_leaves_out_a_container_without_a_state() {
        let info = |state: Option<ContainerState>| ContainerInspectResponse {
            id: Some("3f2a".into()),
            name: Some("/job-1".into()),
            state,
            ..Default::default()
        };
        let created = info(Some(state(ContainerStateStatusEnum::CREATED)));
        let mut expected = ContainerSummary::new("job-1", ContainerStatus::Created);
        expected.id = Some("3f2a".into());
        assert_eq!(summary(&created), Some(expected));
        assert_eq!(summary(&info(None)), None, "no state");
        assert_eq!(summary(&info(Some(ContainerState::default()))), None, "no status");
        assert_eq!(summary(&info(Some(state(ContainerStateStatusEnum::EMPTY)))), None, "an empty status");
    }

    #[test]
    fn docker_errors_map_onto_kinds() {
        let io = DockerError::IOError { err: std::io::Error::from(std::io::ErrorKind::ConnectionRefused) };
        assert_eq!(kind_of(&io), ErrorKind::DaemonUnavailable);
        assert_eq!(kind_of(&DockerError::RequestTimeoutError), ErrorKind::DaemonUnavailable);
        assert_eq!(kind_of(&DockerError::SocketNotFoundError("/x.sock".into())), ErrorKind::DaemonUnavailable);
        assert_eq!(kind_of(&server(409, "in use")), ErrorKind::Conflict);
        assert_eq!(kind_of(&server(400, "bad")), ErrorKind::InvalidSpec);
        for other in [404, 403, 500] {
            assert_eq!(kind_of(&server(other, "x")), ErrorKind::Other, "{other}");
        }
        assert_eq!(kind_of(&DockerError::UnsupportedURISchemeError { uri: "ssh://h".into() }), ErrorKind::Other);
        let error = fail("start", "job-1", &server(400, "no such executable"));
        assert_eq!(error, ContainerError::new(ErrorKind::InvalidSpec, "start job-1: no such executable"));
    }

    #[test]
    fn a_log_read_answered_with_501_is_unsupported_and_a_500_stays_other() {
        let message = "configured logging driver does not support reading";
        let error = log_read_failed("job-1", &server(501, message));
        assert_eq!(error, ContainerError::new(ErrorKind::Unsupported, format!("logs of job-1: {message}")));
        assert!(!error.is_retryable());
        assert_eq!(log_read_failed("job-1", &server(500, "boom")).kind, ErrorKind::Other);
        assert_eq!(log_read_failed("job-1", &DockerError::RequestTimeoutError).kind, ErrorKind::DaemonUnavailable);
        assert_eq!(kind_of(&server(501, message)), ErrorKind::Other, "only a log read maps the 501");
    }

    #[test]
    fn used_up_address_pools_are_a_conflict() {
        for (status, text) in [
            (400, "all predefined address pools have been fully subnetted"),
            (404, "could not find an available, non-overlapping IPv4 address pool among the defaults"),
        ] {
            let error = create_network_failed("agent-1-net", &server(status, text));
            assert_eq!(error.kind, ErrorKind::Conflict, "{status}");
            assert_eq!(error.message, format!("create network agent-1-net: {text}"));
        }
        assert_eq!(create_network_failed("n", &server(400, "bad option")).kind, ErrorKind::InvalidSpec);
        assert_eq!(create_network_failed("n", &server(500, "boom")).kind, ErrorKind::Other);
    }

    #[test]
    fn a_sweep_counts_404_as_gone_and_409_only_for_a_container() {
        for resource in [Resource::Container, Resource::Network, Resource::Volume] {
            assert!(gone(resource, &server(404, "no such")), "{resource:?}");
            assert_eq!(gone(resource, &server(409, "busy")), resource == Resource::Container, "{resource:?}");
            assert!(!gone(resource, &server(500, "internal")), "{resource:?}");
            assert!(!gone(resource, &DockerError::RequestTimeoutError), "{resource:?}");
        }
    }

    #[test]
    fn a_pull_error_naming_a_missing_image_is_image_not_found() {
        assert!(image_unknown(&server(404, "anything")));
        for text in ["manifest for busybox:nope not found: manifest unknown", "repository does not exist", "Not Found"]
        {
            assert!(image_unknown(&DockerError::DockerStreamError { error: text.into() }), "{text}");
        }
        assert!(!image_unknown(&DockerError::DockerStreamError { error: "toomanyrequests".into() }));
        assert!(!image_unknown(&server(500, "internal")));
        assert!(!image_unknown(&DockerError::RequestTimeoutError));
    }

    #[test]
    fn secret_values_are_scrubbed_longest_first() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.secret_env.insert("A".into(), "abc".into());
        spec.secret_env.insert("B".into(), "abcdef".into());
        spec.secret_env.insert("EMPTY".into(), String::new());
        spec.env.insert("PLAIN".into(), "visible".into());
        assert_eq!(scrub("bad env abcdef and abc, visible", &spec), "bad env *** and ***, visible");
    }

    #[test]
    fn an_env_name_docker_cannot_take_is_found_by_name() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.env.insert("OK".into(), "1".into());
        assert_eq!(bad_env_name(&spec), None);
        spec.secret_env.insert("A=B".into(), "s3cret".into());
        assert_eq!(bad_env_name(&spec), Some("A=B"));
        spec.secret_env.clear();
        spec.env.insert(String::new(), "1".into());
        assert_eq!(bad_env_name(&spec), Some(""));
    }

    #[test]
    fn a_bare_repository_is_pulled_as_latest() {
        assert_eq!(pull_reference("busybox"), "busybox:latest");
        assert_eq!(pull_reference("localhost:5000/team/app"), "localhost:5000/team/app:latest");
        assert_eq!(pull_reference("busybox:1.37.0"), "busybox:1.37.0");
        assert_eq!(pull_reference("alpine@sha256:abc"), "alpine@sha256:abc");
    }

    fn target(path: &str, writable: bool) -> MountTarget {
        MountTarget::new(path, Mounted::Mount { writable })
    }

    #[test]
    fn volume_and_bind_mounts_and_the_tmpfs_of_the_host_config_are_targets() {
        let point = |typ: &str, destination: &str, rw: bool| MountPoint {
            typ: Some(typ.into()),
            destination: Some(destination.into()),
            rw: Some(rw),
            ..Default::default()
        };
        let mounts = [point("volume", "/work", true), point("bind", "/in/", false), point("npipe", "/pipe", true)];
        assert_eq!(mount_targets(&mounts, None), [target("/work", true), target("/in", false)]);
        let tmpfs = HashMap::from([("/scratch".to_owned(), "size=1024".to_owned())]);
        assert_eq!(mount_targets(&[], Some(&tmpfs)), [MountTarget::new("/scratch", Mounted::Tmpfs)]);
    }

    fn entries(tar: &[u8]) -> Vec<(String, u32, u64, u64, u64, Vec<u8>)> {
        let mut archive = tar::Archive::new(tar);
        archive
            .entries()
            .unwrap()
            .map(|entry| {
                let mut entry = entry.unwrap();
                let header = entry.header().clone();
                let mut contents = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut contents).unwrap();
                let path = entry.path().unwrap().display().to_string();
                (
                    path,
                    header.mode().unwrap(),
                    header.uid().unwrap(),
                    header.gid().unwrap(),
                    header.mtime().unwrap(),
                    contents,
                )
            })
            .collect()
    }

    #[test]
    fn a_writable_root_gets_one_tar_at_the_root() {
        let mut script = CopyFile::new("/work/run.sh", "echo hi");
        script.mode = 0o755;
        let long = format!("/work/{}/file", "d".repeat(120));
        let files = [script, CopyFile::new("/etc/job.json", "{}"), CopyFile::new(long.clone(), "x")];
        let uploads = uploads("job-1", &files, false, &[target("/work", true)]).unwrap();
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].dir, "/");
        let entries = entries(&uploads[0].tar);
        assert_eq!(entries[0], ("work/run.sh".into(), 0o755, 0, 0, 0, b"echo hi".to_vec()));
        assert_eq!(entries[1], ("etc/job.json".into(), 0o644, 0, 0, 0, b"{}".to_vec()));
        assert_eq!(entries[2].0, &long[1..], "a long path survives");
    }

    #[test]
    fn a_read_only_root_gets_one_tar_per_mount() {
        let mounts = [target("/work", true), target("/work/cache", true), target("/out", true)];
        let files =
            [CopyFile::new("/work/a", "1"), CopyFile::new("/out/b/c", "2"), CopyFile::new("/work/cache/d", "3")];
        let uploads = uploads("job-1", &files, true, &mounts).unwrap();
        let dirs: Vec<&str> = uploads.iter().map(|u| u.dir.as_str()).collect();
        assert_eq!(dirs, ["/out", "/work", "/work/cache"]);
        assert_eq!(entries(&uploads[0].tar)[0].0, "b/c");
        assert_eq!(entries(&uploads[1].tar)[0].0, "a");
        assert_eq!(entries(&uploads[2].tar)[0].0, "d", "the deepest mount holds it");
    }

    #[test]
    fn a_path_off_every_mount_of_a_read_only_root_is_refused() {
        let mounts = [target("/work", true)];
        let files = [CopyFile::new("/work/a", "1"), CopyFile::new("/etc/b", "2")];
        let error = uploads("job-1", &files, true, &mounts).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidSpec);
        assert!(error.message.contains("/etc/b"), "{error}");
        for read_only_root in [false, true] {
            let mount_itself = [CopyFile::new("/work/", "1")];
            let error = uploads("job-1", &mount_itself, read_only_root, &mounts).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidSpec, "{read_only_root}");
        }
        let sibling = [CopyFile::new("/workspace/a", "1")];
        assert_eq!(uploads("job-1", &sibling, true, &mounts).unwrap_err().kind, ErrorKind::InvalidSpec);
    }

    #[test]
    fn a_path_on_a_tmpfs_is_refused_on_a_writable_root() {
        let mounts = [MountTarget::new("/scratch", Mounted::Tmpfs)];
        let files = [CopyFile::new("/etc/a", "1"), CopyFile::new("/scratch/c", "2")];
        let error = uploads("job-1", &files, false, &mounts).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidSpec);
        assert!(error.message.contains("/scratch/c"), "{error}");
    }

    #[test]
    fn the_archive_stat_tells_a_folder_a_link_and_anything_else() {
        assert!(matches!(stat_of(GO_MODE_DIR | 0o755, ""), Stat::Folder));
        assert!(matches!(stat_of(GO_MODE_DIR | 0o1777, ""), Stat::Folder), "with the sticky bit");
        assert!(matches!(stat_of(GO_MODE_SYMLINK | 0o777, "/run"), Stat::Link(target) if target == "/run"));
        assert!(matches!(stat_of(0o644, ""), Stat::Other), "a regular file");
        assert!(matches!(stat_of(1 << 26 | 0o660, ""), Stat::Other), "a device");
    }

    fn make(path: &str, mode: u32, mount: Option<&str>) -> Make {
        let parts = |p: &str| p.split('/').filter(|p| !p.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        Make { parts: parts(path), mode, mount: mount.map(parts) }
    }

    #[test]
    fn the_tar_of_make_dirs_holds_the_folders_parents_first_with_their_modes() {
        let made = [make("/run/app", 0o755, None), make("/run/app/sock", 0o777, None), make("/tmp/out", 0o700, None)];
        let uploads = dir_uploads("job-1", &made).unwrap();
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].dir, "/");
        let mut archive = tar::Archive::new(uploads[0].tar.as_slice());
        let headers: Vec<(String, tar::EntryType, u32, u64, u64, u64)> = archive
            .entries()
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let header = entry.header();
                let path = entry.path().unwrap().display().to_string();
                let size = header.size().unwrap();
                (path, header.entry_type(), header.mode().unwrap(), header.uid().unwrap(), header.gid().unwrap(), size)
            })
            .collect();
        let folder = tar::EntryType::Directory;
        assert_eq!(
            headers,
            [
                ("run/app/".to_owned(), folder, 0o755, 0, 0, 0),
                ("run/app/sock/".to_owned(), folder, 0o777, 0, 0, 0),
                ("tmp/out/".to_owned(), folder, 0o700, 0, 0, 0),
            ]
        );
    }

    #[test]
    fn a_read_only_root_gets_one_folder_tar_per_mount() {
        let made = [
            make("/work/cache", 0o755, Some("/work")),
            make("/work/cache/a", 0o777, Some("/work")),
            make("/out/x", 0o777, Some("/out")),
        ];
        let uploads = dir_uploads("job-1", &made).unwrap();
        let dirs: Vec<&str> = uploads.iter().map(|u| u.dir.as_str()).collect();
        assert_eq!(dirs, ["/out", "/work"]);
        let paths = |tar: &[u8]| -> Vec<String> {
            let mut archive = tar::Archive::new(tar);
            archive.entries().unwrap().map(|e| e.unwrap().path().unwrap().display().to_string()).collect()
        };
        assert_eq!(paths(&uploads[0].tar), ["x/"]);
        assert_eq!(paths(&uploads[1].tar), ["cache/", "cache/a/"]);
    }

    #[test]
    fn a_path_on_a_read_only_mount_is_refused() {
        let mounts = [target("/in", false), target("/in/rw", true)];
        for read_only_root in [false, true] {
            let error = uploads("job-1", &[CopyFile::new("/in/a", "1")], read_only_root, &mounts).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidSpec, "{read_only_root}");
            uploads("job-1", &[CopyFile::new("/in/rw/a", "1")], read_only_root, &mounts).unwrap();
        }
    }

    #[test]
    fn runtime_info_takes_arch_and_os_as_docker_gives_them() {
        let version = SystemVersion { arch: Some("arm64".into()), os: Some("linux".into()), ..Default::default() };
        assert_eq!(runtime_info(&version, &SystemInfo::default()).unwrap(), RuntimeInfo::new("arm64", "linux"));
    }

    #[test]
    fn runtime_info_takes_the_daemon_id_of_info_and_an_empty_one_is_none() {
        let version = SystemVersion { arch: Some("arm64".into()), os: Some("linux".into()), ..Default::default() };
        let system = SystemInfo { id: Some("4f2a:ZQ7Y".into()), ..Default::default() };
        let info = runtime_info(&version, &system).unwrap();
        assert_eq!(info, RuntimeInfo::new("arm64", "linux").with_id("4f2a:ZQ7Y"));
        assert_eq!(info.id.as_deref(), Some("4f2a:ZQ7Y"));
        let empty = SystemInfo { id: Some(String::new()), ..Default::default() };
        assert_eq!(runtime_info(&version, &empty).unwrap().id, None);
    }

    #[test]
    fn a_missing_or_empty_arch_or_os_is_other() {
        let cases = [
            (None, Some("linux"), "Arch"),
            (Some(""), Some("linux"), "Arch"),
            (Some("amd64"), None, "Os"),
            (Some("amd64"), Some(""), "Os"),
        ];
        for (arch, os, name) in cases {
            let version = SystemVersion { arch: arch.map(Into::into), os: os.map(Into::into), ..Default::default() };
            let error = runtime_info(&version, &SystemInfo::default()).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Other, "{error}");
            assert_eq!(error.message, format!("docker /version gave no {name}"));
        }
    }
}
