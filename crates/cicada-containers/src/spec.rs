//! What a caller asks the runtime for: a container, its mounts and networks, a network, a volume, files and labels.

use std::collections::BTreeMap;
use std::fmt;

/// A container to create. Make one with [`ContainerSpec::new`] and set the other fields by name; every field not set
/// is the image's or the runtime's default, and the hardening fields are off.
#[non_exhaustive]
#[derive(Clone, PartialEq, Eq)]
pub struct ContainerSpec {
    /// The container's name: its identity, chosen by its owner. [`create`](crate::ContainerRuntime::create) keeps an
    /// existing container of this name.
    pub name: String,
    /// The image, such as `alpine:3`.
    pub image: String,
    /// Replaces the image's entrypoint.
    pub entrypoint: Option<Vec<String>>,
    /// Replaces the image's command.
    pub command: Option<Vec<String>>,
    /// The working directory.
    pub workdir: Option<String>,
    /// Plain environment variables.
    pub env: BTreeMap<String, String>,
    /// Secret environment variables: `Debug` shows their names only, and a backend never puts their values on a
    /// command line.
    pub secret_env: BTreeMap<String, String>,
    /// Labels, by which [`list`](crate::ContainerRuntime::list) and [`sweep`](crate::ContainerRuntime::sweep) find it.
    pub labels: BTreeMap<String, String>,
    /// The user (and group) the process runs as, such as `1000:1000`.
    pub user: Option<String>,
    /// A CPU limit in thousandths of a CPU: 1500 is one and a half.
    pub cpu_millis: Option<u64>,
    /// A memory limit in bytes.
    pub memory_bytes: Option<u64>,
    /// Volumes and bind mounts.
    pub mounts: Vec<Mount>,
    /// The networks it joins.
    pub network: Networking,
    /// Mounts the root file system read-only. With it, [`copy_in`](crate::ContainerRuntime::copy_in) writes only to a
    /// volume or a bind mount.
    pub read_only_root: bool,
    /// Drops every Linux capability.
    pub drop_all_capabilities: bool,
    /// Keeps the process from gaining privileges (`no-new-privileges`).
    pub no_new_privileges: bool,
    /// In-memory file systems, mounted at start.
    pub tmpfs: Vec<Tmpfs>,
    /// Runs an init process as PID 1, which forwards signals and reaps children.
    pub init: bool,
    /// The most processes the container may run.
    pub pids_limit: Option<u64>,
    /// Makes the container wait for secret files, which
    /// [`start_with_files`](crate::ContainerRuntime::start_with_files) writes onto a tmpfs of it before its command
    /// runs; [`start`](crate::ContainerRuntime::start) then runs the command with none. The files never land on the
    /// runtime's disk and are gone with the container. The image needs `/bin/sh`, `dd` and `chmod` (busybox or
    /// coreutils). On Docker an image without `/bin/sh`, such as a distroless one, fails the start with `InvalidSpec`;
    /// one without `dd` or `chmod` exits 1 with a `cicada:` message in its logs before its command runs. The tmpfs must
    /// be writable by the container's [`user`](Self::user), through its [`uid`](Tmpfs::uid), [`gid`](Tmpfs::gid) or
    /// [`mode`](Tmpfs::mode); the files are owned by that user. The command keeps the image's umask.
    pub secret_files: bool,
    /// When the image is pulled: only when the machine lacks it (the default), never, or before every create that
    /// makes a container. It acts only when [`create`](crate::ContainerRuntime::create) makes a container; a create
    /// of an existing name pulls nothing. The fake runtime models no images, so there it changes nothing.
    pub pull: PullPolicy,
    /// Namespaced kernel parameters of the container, such as `net.ipv4.ip_forward` = `0`: `net.*`, `fs.mqueue.*`,
    /// the IPC sysctls `kernel.msgmax`, `kernel.msgmnb`, `kernel.msgmni`, `kernel.sem`, `kernel.shmall`,
    /// `kernel.shmmax`, `kernel.shmmni` and `kernel.shm_rmid_forced`, and `kernel.domainname` (not `kernel.hostname`,
    /// which Docker sets itself). A name in that set that the kernel lacks, such as `net.bogus`, still fails at start.
    /// [`create`](crate::ContainerRuntime::create) fails with `InvalidSpec`, before anything is made, for another
    /// name, an empty one, one with whitespace, `=` or a control character, or a value with a control character. A
    /// value may hold spaces. Values are not secret: `Debug` shows them.
    pub sysctls: BTreeMap<String, String>,
    /// Resource limits of the container's processes by name, such as `core` with soft and hard limit 0, which keeps a
    /// crash from writing a core dump (one could put a secret file on a volume). The names are Docker's: `core`,
    /// `cpu`, `data`, `fsize`, `locks`, `memlock`, `msgqueue`, `nice`, `nofile`, `nproc`, `rss`, `rtprio`, `rttime`,
    /// `sigpending` and `stack`. [`create`](crate::ContainerRuntime::create) fails with `InvalidSpec`, before
    /// anything is made, for another name, a limit below -1 or a soft limit above the hard one; -1 means unlimited.
    /// A valid limit that the host does not allow, such as `nofile` unlimited (above the kernel's `fs.nr_open`) or,
    /// on rootless Docker, a hard limit above the daemon's own, still fails at start. Limits are not secret: `Debug`
    /// shows them.
    pub ulimits: BTreeMap<String, Ulimit>,
    /// The OCI runtime the daemon runs the container under, such as gVisor's `runsc`; `None`, the default, is the
    /// daemon's default runtime (`runc` on most machines). Which runtimes exist is the daemon admin's choice, and the
    /// host sets this, not an author: the name is checked for its form only ([`check_runtime_name`]), and
    /// [`create`](crate::ContainerRuntime::create) fails with `InvalidSpec`, before anything is made, for a malformed
    /// one. On Docker a name the daemon does not know fails `create` with Docker's own message as `InvalidSpec`.
    /// gVisor by default keeps a container's writes to its own file system inside the sandbox, where
    /// [`copy_out`](crate::ContainerRuntime::copy_out) from the host side does not see them: the daemon's `runsc`
    /// entry must run with `--overlay2=none` (in `runtimeArgs` of Docker's `daemon.json`).
    pub runtime: Option<String>,
}

impl ContainerSpec {
    /// A container `name` of `image`, with every other field at its default.
    pub fn new(name: impl Into<String>, image: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            image: image.into(),
            entrypoint: None,
            command: None,
            workdir: None,
            env: BTreeMap::new(),
            secret_env: BTreeMap::new(),
            labels: BTreeMap::new(),
            user: None,
            cpu_millis: None,
            memory_bytes: None,
            mounts: Vec::new(),
            network: Networking::Default,
            read_only_root: false,
            drop_all_capabilities: false,
            no_new_privileges: false,
            tmpfs: Vec::new(),
            init: false,
            pids_limit: None,
            secret_files: false,
            pull: PullPolicy::IfMissing,
            sysctls: BTreeMap::new(),
            ulimits: BTreeMap::new(),
            runtime: None,
        }
    }

    /// Fails with `Conflict` when this spec carries the [`PREFIX_LABEL`](crate::PREFIX_LABEL) and `found`, the value of
    /// that label on the container that has the spec's name, is another one or none.
    #[cfg(any(feature = "docker", feature = "testing"))]
    pub(crate) fn check_owner(&self, found: Option<&String>) -> Result<(), crate::ContainerError> {
        match self.labels.get(crate::PREFIX_LABEL) {
            Some(prefix) if found != Some(prefix) => Err(crate::ContainerError::new(
                crate::ErrorKind::Conflict,
                crate::actor::name_taken(&self.name, prefix),
            )),
            _ => Ok(()),
        }
    }

    /// Fails with `InvalidSpec` for the first sysctl outside the namespaced set or with a bad name or value
    /// ([`sysctls`](Self::sysctls)).
    #[cfg(any(feature = "docker", feature = "testing"))]
    pub(crate) fn check_sysctls(&self) -> Result<(), crate::ContainerError> {
        for (name, value) in &self.sysctls {
            let problem = if name.is_empty() {
                Some("is empty")
            } else if name.chars().any(|c| c.is_whitespace() || c.is_control() || c == '=') {
                Some("holds whitespace, `=` or a control character")
            } else if !namespaced(name) {
                Some("is not a namespaced sysctl")
            } else if value.chars().any(char::is_control) {
                Some("has a value with a control character")
            } else {
                None
            };
            if let Some(problem) = problem {
                return Err(crate::ContainerError::new(
                    crate::ErrorKind::InvalidSpec,
                    format!("create {}: sysctl {name:?} {problem}", self.name),
                ));
            }
        }
        Ok(())
    }

    /// Fails with `InvalidSpec` for a malformed [`runtime`](Self::runtime) ([`check_runtime_name`]).
    #[cfg(any(feature = "docker", feature = "testing"))]
    pub(crate) fn check_runtime(&self) -> Result<(), crate::ContainerError> {
        match &self.runtime {
            Some(runtime) => check_runtime_name(runtime).map_err(|error| {
                crate::ContainerError::new(error.kind, format!("create {}: {}", self.name, error.message))
            }),
            None => Ok(()),
        }
    }

    /// Fails with `InvalidSpec` for the first ulimit with a name outside Docker's list, a limit below -1, or a soft
    /// limit above the hard one ([`ulimits`](Self::ulimits)).
    #[cfg(any(feature = "docker", feature = "testing"))]
    pub(crate) fn check_ulimits(&self) -> Result<(), crate::ContainerError> {
        for (name, limit) in &self.ulimits {
            let unlimited = |value: i64| if value == -1 { i64::MAX } else { value };
            let problem = if !ULIMITS.contains(&name.as_str()) {
                Some("is not one of Docker's ulimits")
            } else if limit.soft < -1 || limit.hard < -1 {
                Some("has a limit below -1")
            } else if unlimited(limit.soft) > unlimited(limit.hard) {
                Some("has a soft limit above its hard limit")
            } else {
                None
            };
            if let Some(problem) = problem {
                return Err(crate::ContainerError::new(
                    crate::ErrorKind::InvalidSpec,
                    format!("create {}: ulimit {name:?} {problem}", self.name),
                ));
            }
        }
        Ok(())
    }
}

/// The most characters of an OCI runtime's name ([`check_runtime_name`]).
const MAX_RUNTIME_NAME: usize = 64;

/// Checks the form of an OCI runtime's name, such as `runsc`, for [`ContainerSpec::runtime`]: 1 to 64 characters, a
/// letter or a digit first, then letters, digits, `_` or `-`. No `.`: Docker 23 and later pass an unknown name with a
/// dot to containerd as a shim's name, which fails only at start. Otherwise `InvalidSpec`, naming the runtime. Whether
/// the daemon has the runtime is not checked here.
///
/// ```
/// use cicada_containers::check_runtime_name;
///
/// assert!(check_runtime_name("runsc").is_ok());
/// assert!(check_runtime_name("kata-runtime").is_ok());
/// assert!(check_runtime_name("run sc").is_err());
/// assert!(check_runtime_name("runsc.v1").is_err());
/// assert!(check_runtime_name("").is_err());
/// ```
pub fn check_runtime_name(name: &str) -> Result<(), crate::ContainerError> {
    let mut chars = name.chars();
    let valid = name.len() <= MAX_RUNTIME_NAME
        && chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    if valid {
        Ok(())
    } else {
        Err(crate::ContainerError::new(
            crate::ErrorKind::InvalidSpec,
            format!(
                "runtime {name:?} is not a runtime name: a letter or a digit first, then only A-Za-z0-9_-, and at \
                 most {MAX_RUNTIME_NAME} characters"
            ),
        ))
    }
}

/// The ulimit names of Docker's command line (go-units).
#[cfg(any(feature = "docker", feature = "testing"))]
const ULIMITS: [&str; 15] = [
    "core",
    "cpu",
    "data",
    "fsize",
    "locks",
    "memlock",
    "msgqueue",
    "nice",
    "nofile",
    "nproc",
    "rss",
    "rtprio",
    "rttime",
    "sigpending",
    "stack",
];

/// Whether `name` is a sysctl that `runc` sets per container: `net.*`, `fs.mqueue.*`, the IPC `kernel.*` sysctls and
/// `kernel.domainname`. Not `kernel.hostname`: Docker always sets the hostname, and that sysctl fails the start.
#[cfg(any(feature = "docker", feature = "testing"))]
fn namespaced(name: &str) -> bool {
    const KERNEL: [&str; 9] = [
        "kernel.msgmax",
        "kernel.msgmnb",
        "kernel.msgmni",
        "kernel.sem",
        "kernel.shmall",
        "kernel.shmmax",
        "kernel.shmmni",
        "kernel.shm_rmid_forced",
        "kernel.domainname",
    ];
    let below = |prefix: &str| name.strip_prefix(prefix).is_some_and(|rest| !rest.is_empty());
    below("net.") || below("fs.mqueue.") || KERNEL.contains(&name)
}

/// When [`create`](crate::ContainerRuntime::create) pulls the image of a container it makes.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullPolicy {
    /// Pulls the image only when the machine does not have it.
    #[default]
    IfMissing,
    /// Never pulls: a missing image fails the create with `ImageNotFound`, and no registry is contacted. For images
    /// built on the machine, whose names a public registry may hold for someone else's image.
    Never,
    /// Pulls before every create that makes a container, so it runs the registry's current image. A failed pull fails
    /// the create with the pull's error; a local image is never used instead.
    Always,
}

impl fmt::Debug for ContainerSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContainerSpec")
            .field("name", &self.name)
            .field("image", &self.image)
            .field("entrypoint", &self.entrypoint)
            .field("command", &self.command)
            .field("workdir", &self.workdir)
            .field("env", &self.env)
            .field("secret_env", &self.secret_env.keys().collect::<Vec<_>>())
            .field("labels", &self.labels)
            .field("user", &self.user)
            .field("cpu_millis", &self.cpu_millis)
            .field("memory_bytes", &self.memory_bytes)
            .field("mounts", &self.mounts)
            .field("network", &self.network)
            .field("read_only_root", &self.read_only_root)
            .field("drop_all_capabilities", &self.drop_all_capabilities)
            .field("no_new_privileges", &self.no_new_privileges)
            .field("tmpfs", &self.tmpfs)
            .field("init", &self.init)
            .field("pids_limit", &self.pids_limit)
            .field("secret_files", &self.secret_files)
            .field("pull", &self.pull)
            .field("sysctls", &self.sysctls)
            .field("ulimits", &self.ulimits)
            .field("runtime", &self.runtime)
            .finish()
    }
}

/// A label `key=value`, by which containers, networks and volumes are listed and swept.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Label {
    /// The label's key.
    pub key: String,
    /// The label's value.
    pub value: String,
}

impl Label {
    /// The label `key=value`.
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self { key: key.into(), value: value.into() }
    }
}

/// A volume or bind mount of a container.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    /// A named volume or a host path.
    pub kind: MountKind,
    /// The volume's name, or the host path of a bind mount.
    pub source: String,
    /// The absolute path in the container.
    pub target: String,
    /// Mounts it read-only.
    pub read_only: bool,
}

impl Mount {
    /// A writable mount of `source` at `target`.
    pub fn new(kind: MountKind, source: impl Into<String>, target: impl Into<String>) -> Self {
        Self { kind, source: source.into(), target: target.into(), read_only: false }
    }
}

/// What a [`Mount`] mounts.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountKind {
    /// A named volume of the runtime.
    Volume,
    /// A path of the host.
    Bind,
}

/// The networks a container joins.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Networking {
    /// The runtime's default network.
    #[default]
    Default,
    /// No network at all.
    None,
    /// These networks, each with its aliases.
    Attach(Vec<NetworkAttachment>),
}

/// A network a container joins, and the names it has there besides its own.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkAttachment {
    /// The network's name.
    pub name: String,
    /// Further names of the container on that network.
    pub aliases: Vec<String>,
}

impl NetworkAttachment {
    /// The network `name`, without aliases.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), aliases: Vec::new() }
    }
}

/// An in-memory file system of a container, mounted at start.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tmpfs {
    /// The absolute path in the container.
    pub target: String,
    /// Its size limit in bytes; the runtime's default when not set.
    pub size_bytes: Option<u64>,
    /// Its permission bits, such as `0o1777`.
    pub mode: Option<u32>,
    /// The user that owns it.
    pub uid: Option<u32>,
    /// The group that owns it.
    pub gid: Option<u32>,
    /// Allows running programs from it; when off, the backend's default applies (Docker's is `noexec`).
    pub exec: bool,
}

impl Tmpfs {
    /// A tmpfs at `target` with the runtime's defaults.
    pub fn new(target: impl Into<String>) -> Self {
        Self { target: target.into(), size_bytes: None, mode: None, uid: None, gid: None, exec: false }
    }
}

/// A resource limit of a container's processes, an entry of [`ulimits`](ContainerSpec::ulimits): -1 means unlimited.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ulimit {
    /// The soft limit, which a process may raise up to the hard one.
    pub soft: i64,
    /// The hard limit.
    pub hard: i64,
}

impl Ulimit {
    /// The limit with soft limit `soft` and hard limit `hard`.
    pub fn new(soft: i64, hard: i64) -> Self {
        Self { soft, hard }
    }
}

/// A network for [`ensure_network`](crate::ContainerRuntime::ensure_network).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkSpec {
    /// The network's name: its identity.
    pub name: String,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
    /// Gives its containers no route outside the network.
    pub internal: bool,
    /// Leaves the bridge without a host address, so containers on this network cannot reach the host or its
    /// published ports through it. Requires `internal`.
    pub isolated: bool,
}

impl NetworkSpec {
    /// A network `name` without labels, with `internal` and `isolated` both false.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), labels: BTreeMap::new(), internal: false, isolated: false }
    }

    #[cfg(any(feature = "docker", feature = "testing"))]
    pub(crate) fn check_isolation(&self) -> Result<(), crate::ContainerError> {
        if self.isolated && !self.internal {
            return Err(crate::ContainerError::new(
                crate::ErrorKind::InvalidSpec,
                format!("ensure network {}: isolated requires internal", self.name),
            ));
        }
        Ok(())
    }
}

/// A volume for [`ensure_volume`](crate::ContainerRuntime::ensure_volume).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeSpec {
    /// The volume's name: its identity.
    pub name: String,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
}

impl VolumeSpec {
    /// A volume `name` without labels.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), labels: BTreeMap::new() }
    }
}

/// A file for [`copy_in`](crate::ContainerRuntime::copy_in) or
/// [`start_with_files`](crate::ContainerRuntime::start_with_files). `Debug` shows its path, mode and length, not its
/// contents.
#[non_exhaustive]
#[derive(Clone, PartialEq, Eq)]
pub struct CopyFile {
    /// The absolute path in the container.
    pub path: String,
    /// The file's contents.
    pub contents: Vec<u8>,
    /// Its permission bits.
    pub mode: u32,
}

impl CopyFile {
    /// A file at `path` with `contents` and mode `0o644`.
    pub fn new(path: impl Into<String>, contents: impl Into<Vec<u8>>) -> Self {
        Self { path: path.into(), contents: contents.into(), mode: 0o644 }
    }
}

impl fmt::Debug for CopyFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CopyFile")
            .field("path", &self.path)
            .field("mode", &format_args!("{:#o}", self.mode))
            .field("len", &self.contents.len())
            .finish()
    }
}

/// A folder for [`make_dirs`](crate::ContainerRuntime::make_dirs): its absolute path and the mode it is made with when
/// it is missing.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyDir {
    /// The absolute path in the container.
    pub path: String,
    /// Its permission bits, at most `0o7777`; an existing folder keeps its own.
    pub mode: u32,
}

impl CopyDir {
    /// A folder at `path` with mode `0o755`.
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into(), mode: 0o755 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_of_a_spec_with_a_secret_shows_its_name_only() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.secret_env.insert("TOKEN".into(), "s3cret".into());
        let debug = format!("{spec:?}");
        assert!(debug.contains("TOKEN"), "{debug}");
        assert!(!debug.contains("s3cret"), "{debug}");
        assert!(!format!("{spec:#?}").contains("s3cret"));
    }

    #[test]
    fn debug_output_of_a_file_shows_no_contents() {
        let file = CopyFile::new("/work/token", "s3cret");
        assert_eq!(format!("{file:?}"), r#"CopyFile { path: "/work/token", mode: 0o644, len: 6 }"#);
    }

    #[test]
    fn a_new_folder_has_mode_0o755() {
        let dir = CopyDir::new("/out");
        assert_eq!((dir.path.as_str(), dir.mode), ("/out", 0o755));
    }

    #[test]
    fn a_new_spec_is_plain() {
        let spec = ContainerSpec::new("job-1", "alpine:3");
        assert!(format!("{spec:?}").contains("secret_files: false"));
        assert_eq!((spec.name.as_str(), spec.image.as_str()), ("job-1", "alpine:3"));
        assert_eq!((spec.entrypoint, spec.command, spec.workdir, spec.user), (None, None, None, None));
        assert!(spec.env.is_empty() && spec.secret_env.is_empty() && spec.labels.is_empty());
        assert!(spec.mounts.is_empty());
        assert_eq!(spec.network, Networking::Default);
        assert_eq!((spec.cpu_millis, spec.memory_bytes, spec.pids_limit), (None, None, None));
        assert!(!spec.read_only_root && !spec.drop_all_capabilities && !spec.no_new_privileges && !spec.init);
        assert!(spec.tmpfs.is_empty() && !spec.secret_files);
        assert_eq!(spec.pull, PullPolicy::IfMissing);
        assert!(spec.sysctls.is_empty() && spec.ulimits.is_empty());
    }

    #[test]
    fn debug_output_shows_the_pull_policy_and_the_sysctls() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.pull = PullPolicy::Never;
        spec.sysctls.insert("net.ipv4.ip_forward".into(), "0".into());
        let debug = format!("{spec:?}");
        assert!(debug.contains("pull: Never"), "{debug}");
        assert!(debug.contains(r#"sysctls: {"net.ipv4.ip_forward": "0"}"#), "{debug}");
    }

    #[test]
    fn debug_output_shows_the_ulimits() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.ulimits.insert("core".into(), Ulimit::new(0, 0));
        let debug = format!("{spec:?}");
        assert!(debug.contains(r#"ulimits: {"core": Ulimit { soft: 0, hard: 0 }}"#), "{debug}");
    }

    #[cfg(any(feature = "docker", feature = "testing"))]
    fn ulimit(name: &str, soft: i64, hard: i64) -> Result<(), crate::ContainerError> {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.ulimits.insert(name.into(), Ulimit::new(soft, hard));
        spec.check_ulimits()
    }

    #[cfg(any(feature = "docker", feature = "testing"))]
    #[test]
    fn dockers_ulimits_within_their_hard_limits_are_accepted() {
        assert!(ContainerSpec::new("job-1", "alpine:3").check_ulimits().is_ok(), "none");
        assert!(ulimit("core", 0, 0).is_ok(), "no core dumps");
        assert!(ulimit("nofile", 1024, 4096).is_ok(), "soft below hard");
        assert!(ulimit("core", -1, -1).is_ok(), "unlimited");
        assert!(ulimit("nofile", 1024, -1).is_ok(), "a finite soft limit below an unlimited hard one");
        for name in super::ULIMITS {
            assert!(ulimit(name, 1, 1).is_ok(), "{name}");
        }
    }

    #[cfg(any(feature = "docker", feature = "testing"))]
    #[test]
    fn other_names_limits_below_minus_one_and_soft_above_hard_are_invalid() {
        for (name, soft, hard, problem) in [
            ("cores", 0, 0, "not one of Docker's"),
            ("", 0, 0, "not one of Docker's"),
            ("CORE", 0, 0, "not one of Docker's"),
            ("core", -2, 0, "below -1"),
            ("core", 0, -2, "below -1"),
            ("nofile", 4096, 1024, "soft limit above"),
            ("nofile", -1, 4096, "soft limit above"),
        ] {
            let error = ulimit(name, soft, hard).unwrap_err();
            assert_eq!(error.kind, crate::ErrorKind::InvalidSpec, "{name:?} {soft} {hard}");
            assert!(error.message.contains(problem) && error.message.contains(&format!("{name:?}")), "{error}");
        }
    }

    #[cfg(any(feature = "docker", feature = "testing"))]
    fn sysctl(name: &str, value: &str) -> Result<(), crate::ContainerError> {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        spec.sysctls.insert(name.into(), value.into());
        spec.check_sysctls()
    }

    #[cfg(any(feature = "docker", feature = "testing"))]
    #[test]
    fn namespaced_sysctls_are_accepted() {
        assert!(ContainerSpec::new("job-1", "alpine:3").check_sysctls().is_ok(), "none");
        for name in [
            "net.ipv4.ip_forward",
            "net.core.somaxconn",
            "fs.mqueue.msg_max",
            "kernel.msgmax",
            "kernel.msgmnb",
            "kernel.msgmni",
            "kernel.sem",
            "kernel.shmall",
            "kernel.shmmax",
            "kernel.shmmni",
            "kernel.shm_rmid_forced",
            "kernel.domainname",
        ] {
            assert!(sysctl(name, "1").is_ok(), "{name}");
        }
        assert!(sysctl("net.ipv4.ip_local_port_range", "40000 50000").is_ok(), "a value with a space");
    }

    #[cfg(any(feature = "docker", feature = "testing"))]
    #[test]
    fn other_sysctls_and_bad_names_or_values_are_invalid() {
        for name in [
            "vm.swappiness",
            "kernel.hostname",
            "kernel.pid_max",
            "kernel.shm",
            "net.",
            "net",
            "fs.mqueue.",
            "fs.file-max",
            "",
            "net.ipv4 .ip_forward",
            "net.ipv4.ip_forward\t",
            "net.ipv4.ip_forward=0",
            "net.ipv4\u{7}",
        ] {
            let error = sysctl(name, "0").unwrap_err();
            assert_eq!(error.kind, crate::ErrorKind::InvalidSpec, "{name:?}");
        }
        let error = sysctl("net.ipv4.ip_forward", "0\n1").unwrap_err();
        assert_eq!(error.kind, crate::ErrorKind::InvalidSpec);
        assert!(error.message.contains("value"), "{error}");
    }

    #[test]
    fn runtime_names_are_checked_for_their_form() {
        for name in ["runsc", "kata-runtime", "io_containerd_runc", "9", &"a".repeat(64)] {
            assert_eq!(check_runtime_name(name), Ok(()), "{name:?}");
        }
        for name in ["", "run sc", "runsc.v1", "-runsc", "_runsc", "runsc/", "rünsc", "runsc\n", &"a".repeat(65)] {
            let error = check_runtime_name(name).unwrap_err();
            assert_eq!(error.kind, crate::ErrorKind::InvalidSpec, "{name:?}");
            assert!(error.message.contains(&format!("runtime {name:?}")), "{error}");
        }
    }

    #[cfg(any(feature = "docker", feature = "testing"))]
    #[test]
    fn a_malformed_runtime_fails_the_specs_check() {
        let mut spec = ContainerSpec::new("job-1", "alpine:3");
        assert!(spec.check_runtime().is_ok(), "none");
        spec.runtime = Some("runsc".into());
        assert!(spec.check_runtime().is_ok());
        for name in ["run sc", "runsc.v1"] {
            spec.runtime = Some(name.into());
            let error = spec.check_runtime().unwrap_err();
            assert_eq!(error.kind, crate::ErrorKind::InvalidSpec);
            assert!(error.message.starts_with(&format!("create job-1: runtime {name:?}")), "{error}");
        }
    }
}
