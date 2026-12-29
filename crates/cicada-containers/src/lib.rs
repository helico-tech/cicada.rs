//! Run containers from Cicada. The short way is one call: [`ContainerSteps::container`] in a flow and
//! [`Containers::run`] in host code run a [`Run`], on a node that hosts [`ContainerActor::generic`]. What it is built
//! on follows.
//!
//! A container runtime for applications on Cicada: the [`ContainerRuntime`] trait, its types and one error type,
//! [`ContainerError`], with a fake, `FakeRuntime`, behind the feature `testing`, and a Docker backend, `DockerRuntime`,
//! behind the feature `docker`. On top of the trait, the container actor, [`ContainerActor`] (ADR 0057): one actor per
//! container under a type name its [`ContainerJob`] chooses, which reconciles the container toward a goal by one armed
//! poll at a time and reports its end once. A host keeps a container's log and output files in its own [`OutputStore`],
//! keyed by container name: [`FolderOutputStore`] keeps them in files under a folder, behind `objects`
//! `ObjectOutputStore` keeps them on a host's object store that several nodes share, and behind `testing` an in-memory
//! one, `MemoryOutputStore`, and the conformance check `check_output_store` serve tests. A [`LogArchiver`] follows the
//! logs of a job's containers into that store in a task of its own, and the actor with the store
//! ([`ContainerActor::with_store`]) keeps the rest of each log and the job's [`Outputs`] there at the end. An
//! [`OrphanWatch`] reports the containers of a job that have no actor, without removing them. The projection
//! [`ContainerJobs`] lists the jobs of every type, and `ContainerRoutes`, behind the feature `http`, serves that list
//! and each job over HTTP (ADR 0132).
//!
//! The runtime's public items name no type of a Docker client, so another backend fits the trait. The crate is an
//! optional layer outside the core (ADR 0056): no library crate of the workspace depends on it but `cicada-agents`,
//! whose agent run is a container job (ADR 0097).
//!
//! **Every call is safe to repeat.** A container is found by its name, which its owner chooses: [`create`] keeps an
//! existing container (but makes one again whose secret files never arrived, [`SECRET_FILES_LOST`]), [`start`] never
//! runs an ended one again, and [`stop`] and [`remove`] of a missing one are `Ok`. So a turn that is replayed after a
//! crash calls the runtime again without harm.
//!
//! **Secrets.** [`ContainerSpec::secret_env`] is kept apart from the plain environment: `Debug` shows only its names,
//! and a backend never puts its values on a command line.
//!
//! ```
//! use cicada_containers::{ContainerSpec, Label};
//!
//! let mut spec = ContainerSpec::new("job-1", "alpine:3");
//! spec.command = Some(vec!["echo".into(), "hello".into()]);
//! spec.secret_env.insert("TOKEN".into(), "s3cret".into());
//! spec.labels.insert("run".into(), "r1".into());
//! assert!(!format!("{spec:?}").contains("s3cret"));
//! assert_eq!(Label::new("run", "r1").key, "run");
//! ```
//!
//! [`create`]: ContainerRuntime::create
//! [`start`]: ContainerRuntime::start
//! [`stop`]: ContainerRuntime::stop
//! [`remove`]: ContainerRuntime::remove

mod actor;
mod archive;
mod calls;
mod container_jobs;
// The collector of every runtime; without one of them, nothing calls it yet.
#[cfg_attr(not(any(test, feature = "testing", feature = "docker")), allow(dead_code))]
mod copy;
// The rule of `make_dirs` for every runtime; without one of them, nothing calls it yet.
#[cfg_attr(not(any(test, feature = "testing", feature = "docker")), allow(dead_code))]
mod dirs;
#[cfg(feature = "docker")]
mod docker;
mod error;
#[cfg(any(test, feature = "testing"))]
mod fake;
#[doc(hidden)]
pub mod log_reader;
// The pager of every runtime; without one of them, nothing calls it yet.
#[cfg_attr(not(any(test, feature = "testing", feature = "docker")), allow(dead_code))]
mod logs;
mod orphans;
mod outputs;
// The rule of `copy_in`, `copy_out` and `make_dirs` for every runtime; without one of them, nothing calls it yet.
#[cfg_attr(not(any(test, feature = "testing", feature = "docker")), allow(dead_code))]
mod paths;
#[cfg(feature = "http")]
mod routes;
mod run;
mod runtime;
mod spec;
mod store_log;

/// What the routes of an agent run in `cicada-agents` (ADR 0149) share with those of container jobs. No part of the
/// API.
#[cfg(feature = "http")]
#[doc(hidden)]
pub mod route_support {
    pub use crate::log_reader::{in_time, late_store};
    pub use crate::routes::files::{FileBody, attachment};
    pub use crate::routes::stopped;
}

pub use actor::{
    CONTAINER_VERSION, Container, ContainerActor, ContainerEnd, ContainerEnded, ContainerJob, ContainerMsg,
    ContainerProgress, ContainerSettings, ContainerState, EndTarget, FailureKind, Goal, Inputs, InvalidContainer,
    Outcome, Outputs, OutputsReport, PREFIX_LABEL, Phase, StoredCopy,
};
pub use archive::{ArchiveSettings, InvalidArchive, LogArchiver};
pub use calls::{ContainerSteps, Containers};
pub use container_jobs::ContainerJobs;
pub use copy::{CopyLimits, CopyOut, SkippedFile};
#[cfg(feature = "docker")]
pub use docker::DockerRuntime;
pub use error::{ContainerError, ErrorKind};
#[cfg(any(test, feature = "testing"))]
pub use fake::{Call, FakeRuntime, Method};
pub use logs::{FollowedLine, LOG_PAGE_MAX, LogCursor, LogFollow, LogLine, LogPage, LogStream};
/// Apache Arrow's `object_store`, the version [`ObjectOutputStore`] is built on, so a host builds its object store with
/// the same one (feature `objects`; `objects-aws` adds its S3 backend and `objects-azure` its Azure Blob backend).
#[cfg(feature = "objects")]
pub use object_store;
pub use orphans::{InvalidOrphanWatch, OrphanSettings, OrphanWatch};
#[cfg(feature = "objects")]
pub use outputs::ObjectOutputStore;
#[doc(hidden)]
pub use outputs::stored_prefix;
pub use outputs::{
    FileContents, FolderOutputStore, LineRule, LogEnd, OpenFile, OutputError, OutputErrorKind, OutputStore, StoredFile,
    StoredLine, check_container_name, clean_output_path, stored_name,
};
#[cfg(any(test, feature = "testing"))]
pub use outputs::{MemoryOutputStore, check_output_store};
#[cfg(feature = "http")]
pub use routes::ContainerRoutes;
pub use run::{GenericJob, Run};
pub use runtime::{
    ContainerRuntime, ContainerStatus, ContainerSummary, NetworkInfo, NetworkRemoval, OUT_OF_MEMORY, Resource,
    RuntimeInfo, SECRET_FILES_LOST, Skipped, Swept,
};
pub use spec::{
    ContainerSpec, CopyDir, CopyFile, Label, Mount, MountKind, NetworkAttachment, NetworkSpec, Networking, PullPolicy,
    Tmpfs, Ulimit, VolumeSpec, check_runtime_name,
};
