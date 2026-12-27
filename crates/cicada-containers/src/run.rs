//! A container described in one value: [`Run`], and the ready-made job [`GenericJob`] that runs it (ADR 0116).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use cicada::prelude::*;
use cicada::time::serde_duration;
use serde::{Deserialize, Serialize};

use crate::{
    ContainerActor, ContainerJob, ContainerRuntime, ContainerSettings, ContainerSpec, InvalidContainer, Outputs,
    clean_output_path,
};

/// A container to run in one call, with [`ContainerSteps::container`](crate::ContainerSteps::container) in a flow or
/// [`Containers::run`](crate::Containers::run) in host code: an image and what a first run needs. The node must host
/// [`ContainerActor::generic`].
///
/// It is the request of the job, so it is saved in the store and shown to whoever may read actors: **put no secret in
/// it**. For secrets, mounts, networks and input files, write a [`ContainerJob`] of your own.
///
/// ```
/// use std::time::Duration;
/// use cicada_containers::Run;
///
/// let run = Run::image("rust:1")
///     .cmd(["cargo", "test"])
///     .env("RUST_BACKTRACE", "1")
///     .workdir("/work")
///     .cpus(1.5)
///     .memory_mib(512)
///     .timeout(Duration::from_secs(600))
///     .outputs("/work/out");
/// assert_eq!(serde_json::to_value(&run)?, serde_json::json!({
///     "image": "rust:1", "cmd": ["cargo", "test"], "env": {"RUST_BACKTRACE": "1"}, "workdir": "/work",
///     "cpuMillis": 1500, "memoryBytes": 536870912, "timeout": "PT10M", "outputs": "/work/out"}));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    /// The image, such as `alpine:3`.
    #[schemars(length(min = 1))]
    pub image: String,
    /// Replaces the image's entrypoint; absent or null: the image's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<Vec<String>>,
    /// Replaces the image's command; absent or null: the image's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd: Option<Vec<String>>,
    /// The environment variables, which are saved in the store: no secrets. Absent: none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// The working directory; absent or null: the image's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workdir: Option<String>,
    /// The user, and group, the program runs as, such as `1000:1000`; absent or null: the image's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// The CPU limit in thousandths of a CPU, above 0; absent or null: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub cpu_millis: Option<u64>,
    /// The memory limit in bytes, above 0; absent or null: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub memory_bytes: Option<u64>,
    /// How long the container may run before it is stopped and ends `timedOut`, as an ISO-8601 duration; absent or
    /// null: the settings' `timeout`.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "serde_duration::option")]
    #[schemars(with = "Option<String>")]
    pub timeout: Option<Duration>,
    /// The absolute path of the folder, or of one file, in the container whose files are kept at the end, in the output
    /// store of the node; absent or null: none. Of a folder at most 1000 files and 64 MiB. A node without an output
    /// store keeps none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub outputs: Option<String>,
}

impl Run {
    /// A run of `image`, such as `alpine:3`, with its own command and no limits.
    pub fn image(image: impl Into<String>) -> Self {
        Self {
            image: image.into(),
            entrypoint: None,
            cmd: None,
            env: BTreeMap::new(),
            workdir: None,
            user: None,
            cpu_millis: None,
            memory_bytes: None,
            timeout: None,
            outputs: None,
        }
    }

    /// Runs `cmd` in place of the image's command: the program and its arguments, without a shell. For a shell, run
    /// it: `["sh", "-c", "make test > report.txt"]`.
    pub fn cmd<S: Into<String>>(mut self, cmd: impl IntoIterator<Item = S>) -> Self {
        self.cmd = Some(cmd.into_iter().map(Into::into).collect());
        self
    }

    /// Replaces the image's entrypoint.
    pub fn entrypoint<S: Into<String>>(mut self, entrypoint: impl IntoIterator<Item = S>) -> Self {
        self.entrypoint = Some(entrypoint.into_iter().map(Into::into).collect());
        self
    }

    /// Sets the environment variable `name` to `value`. It is saved in the store: no secrets.
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(name.into(), value.into());
        self
    }

    /// Runs the program in the folder `workdir`.
    pub fn workdir(mut self, workdir: impl Into<String>) -> Self {
        self.workdir = Some(workdir.into());
        self
    }

    /// Runs the program as `user`, such as `1000:1000`.
    pub fn user(mut self, user: impl Into<String>) -> Self {
        self.user = Some(user.into());
        self
    }

    /// Limits the container to `cpus` CPUs, such as 1.5, to a thousandth of one. A limit that is not above 0 ends the
    /// container `failed` as `notStarted`.
    pub fn cpus(mut self, cpus: f64) -> Self {
        // The cast makes 0 of a NaN and of a negative number, which the job refuses.
        self.cpu_millis = Some((cpus * 1000.0).round() as u64);
        self
    }

    /// Limits the container to `mib` MiB of memory, without swap: over it, the container ends `failed` as
    /// `outOfMemory`. 0 ends it `failed` as `notStarted`.
    pub fn memory_mib(mut self, mib: u64) -> Self {
        self.memory_bytes = Some(mib.saturating_mul(1 << 20));
        self
    }

    /// Stops the container when it runs longer than `timeout`, whatever the settings say: it ends `timedOut`.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Keeps the files of the folder `outputs` of the container, or that one file, when the container ends: at most
    /// 1000 files and 64 MiB, in the output store of the node ([`ContainerActor::with_store`]). A program that failed
    /// or was stopped leaves its files too. The end says what was kept in [`outputs`](crate::ContainerEnd::outputs),
    /// which is none on a node without an output store: it keeps no file. A path that is relative, has a `..` part or
    /// names no file, such as `/`, ends the container `failed` as `notStarted`.
    pub fn outputs(mut self, outputs: impl Into<String>) -> Self {
        self.outputs = Some(outputs.into());
        self
    }
}

/// The ready-made container job (ADR 0116), of the type `cicada.container`: its request is a [`Run`]. Host it with
/// [`ContainerActor::generic`], and limit its images with [`ContainerActor::images`].
#[derive(Debug, Clone, Default)]
pub struct GenericJob {
    /// The images it runs; `None`: every one.
    images: Option<Vec<String>>,
}

impl ContainerJob for GenericJob {
    const TYPE: &'static str = "cicada.container";
    // 2: the request has `outputs`.
    const VERSION: u32 = 2;
    type Request = Run;

    fn spec(&self, name: &str, run: &Run) -> Result<ContainerSpec, String> {
        if let Some(images) = &self.images
            && !images.iter().any(|allowed| allows(allowed, &run.image))
        {
            let allowed = if images.is_empty() { "none".to_owned() } else { images.join(", ") };
            return Err(format!("the image `{}` is not one this node runs; it allows {allowed}", run.image));
        }
        // Docker takes a limit of 0 as no limit.
        if run.cpu_millis == Some(0) || run.memory_bytes == Some(0) {
            return Err("a CPU or memory limit must be above 0".to_owned());
        }
        // At the end it would leave the container behind, with its outputs not collected.
        if let Some(path) = &run.outputs {
            clean_output_path(path).map_err(|e| format!("outputs: {}", e.message))?;
        }
        let mut spec = ContainerSpec::new(name, &run.image);
        spec.entrypoint = run.entrypoint.clone();
        spec.command = run.cmd.clone();
        spec.env = run.env.clone();
        spec.workdir = run.workdir.clone();
        spec.user = run.user.clone();
        spec.cpu_millis = run.cpu_millis;
        spec.memory_bytes = run.memory_bytes;
        Ok(spec)
    }

    fn timeout(&self, run: &Run, settings: Option<Duration>) -> Option<Duration> {
        run.timeout.or(settings)
    }

    fn outputs(&self, run: &Run) -> Option<Outputs> {
        run.outputs.as_ref().map(Outputs::new)
    }
}

/// Whether the entry `allowed` of a list of images lets `image` run: the same text; for `<name>:*`, any tag or digest
/// of that name; for `<path>/*`, anything below it.
fn allows(allowed: &str, image: &str) -> bool {
    let Some(start) = allowed.strip_suffix('*') else { return allowed == image };
    // After `name:` a `/` would make `name` a registry's host and the text before the `/` its port.
    image.strip_prefix(start).is_some_and(|rest| !rest.is_empty() && !(start.ends_with(':') && rest.contains('/')))
}

impl ContainerActor<GenericJob> {
    /// The ready-made container actor, of the type `cicada.container`: it runs any [`Run`] it is asked for, on
    /// `runtime`, with `settings`. Host it once, and flows and host code run containers in one call. `runtime` is a
    /// `DockerRuntime`, a `FakeRuntime` or an `Arc<dyn ContainerRuntime>`.
    ///
    /// It runs **every image**: whoever may create actors on the node, such as with a token of its HTTP API, runs any
    /// program on the machine of the runtime. Close it with [`images`](Self::images).
    ///
    /// ```
    /// use cicada_containers::{ContainerActor, ContainerSettings, FakeRuntime};
    ///
    /// let runtime = FakeRuntime::new(); // `DockerRuntime::new()` outside tests
    /// let settings = ContainerSettings::new("job-")?;
    /// let actor = ContainerActor::generic(runtime, settings).images(["alpine:3", "rust:*", "ghcr.io/acme/*"])?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn generic(runtime: impl Into<Arc<dyn ContainerRuntime>>, settings: ContainerSettings) -> Self {
        Self::new(GenericJob::default(), runtime.into(), settings)
    }

    /// This actor type for only these images; a container of another one ends `failed` as `notStarted`, with a reason
    /// that names it. An empty list runs nothing. Each entry is one of:
    ///
    /// - a whole name, such as `alpine:3`, which allows that text alone: not `alpine`, nor
    ///   `docker.io/library/alpine:3`;
    /// - a name with `:*`, such as `alpine:*`, which allows every tag of it, but not `alpine` without one;
    /// - a path with `/*`, such as `ghcr.io/acme/*`, which allows every image below it.
    ///
    /// A `*` anywhere else is an error. The list is read when a container is created: one that runs already goes on.
    pub fn images<S: Into<String>>(mut self, images: impl IntoIterator<Item = S>) -> Result<Self, InvalidContainer> {
        let images: Vec<String> = images.into_iter().map(Into::into).collect();
        for image in &images {
            let start = image.strip_suffix('*').unwrap_or(image);
            let wild = start.len() < image.len();
            let named = start.trim_end_matches([':', '/']);
            if named.is_empty() || start.contains('*') || (wild && named.len() == start.len()) {
                return Err(InvalidContainer(format!(
                    "the image {image:?} must be a whole name, or end in `:*` or `/*`, such as `ghcr.io/acme/*`"
                )));
            }
        }
        self.job.images = Some(images);
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_allows_its_text_its_tags_or_what_is_below_it() {
        for (allowed, image, expected) in [
            ("alpine:3", "alpine:3", true),
            ("alpine:3", "alpine:3.20", false),
            ("alpine:3", "alpine", false),
            ("alpine:*", "alpine:3", true),
            ("alpine:*", "alpine:3@sha256:ab", true),
            ("alpine:*", "alpine", false),
            ("alpine:*", "alpine:", false),
            ("alpine:*", "alpine-evil:3", false),
            // The registry at port 5000 of the host `alpine`.
            ("alpine:*", "alpine:5000/evil", false),
            ("ghcr.io/acme/*", "ghcr.io/acme/scan:1", true),
            ("ghcr.io/acme/*", "ghcr.io/acme/tools/scan:1", true),
            ("ghcr.io/acme/*", "ghcr.io/acme-evil/scan:1", false),
            ("ghcr.io/acme/*", "ghcr.io/acme/", false),
        ] {
            assert_eq!(allows(allowed, image), expected, "{allowed} for {image}");
        }
    }

    #[test]
    fn a_limit_that_is_not_above_zero_is_refused() {
        for run in [
            Run::image("a").cpus(0.0),
            Run::image("a").cpus(-1.0),
            Run::image("a").cpus(f64::NAN),
            Run::image("a").cpus(0.0001),
            Run::image("a").memory_mib(0),
        ] {
            assert!(GenericJob::default().spec("j", &run).is_err_and(|e| e.contains("above 0")), "{run:?}");
        }
    }

    #[test]
    fn an_outputs_path_that_names_no_file_is_refused() {
        for bad in ["", "out", "/", "/out/../etc"] {
            let refused = GenericJob::default().spec("j", &Run::image("a").outputs(bad)).unwrap_err();
            assert!(refused.starts_with("outputs: "), "{bad}: {refused}");
        }
        assert!(GenericJob::default().spec("j", &Run::image("a").outputs("/out/")).is_ok());
    }
}
