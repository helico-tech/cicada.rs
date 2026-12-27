//! The agent container: a container job whose actors each run one agent container on its run's own network,
//! [`AgentContainer`].

use std::fmt;
use std::marker::PhantomData;
use std::path::Path;
use std::time::Duration;

use cicada::prelude::JsonSchema;
use cicada_containers::{
    ContainerJob, ContainerSpec, CopyFile, CopyLimits, Inputs, Mount, MountKind as ContainerMountKind,
    NetworkAttachment, NetworkSpec, Networking, Outputs, PullPolicy, StoredCopy,
};
use cicada_sandbox::{Effort as SandboxEffort, HarnessSpec as SandboxHarness, RunFile};
use serde::{Deserialize, Serialize};

use crate::policy::{MountKind, Pull, Resolved};
use crate::run::{AGENTS_VERSION, Runs};
use crate::spec::{Effort, HarnessSpec, RunSpec};

/// The most processes and threads in an agent container.
pub const PIDS_LIMIT: u64 = 512;

/// The longest turn of an agent container's actor: 35 minutes, for the pull of a large image in its create step.
pub const CONTAINER_MAX_TURN: Duration = Duration::from_secs(35 * 60);

/// The label of a run's network, set to the run's address, by which an operator finds and prunes one left behind:
/// `docker network prune --filter label=cicada.agent-run`.
pub const RUN_LABEL: &str = "cicada.agent-run";

/// The name of an agent container on its run's network.
const AGENT_ALIAS: &str = "agent";

/// The URL of a run's door on its run's network, as the agent's run file names it.
const DOOR_URL: &str = "http://door:8080";

/// The most entries of an agent container's `/out` that its copy keeps.
const OUTPUT_FILES: u32 = 1000;

/// The room past `outputBytes` for `end.json` in the copy of a run that asks for changes, besides the patch's.
const END_ROOM_BYTES: u64 = 64 * 1024;

/// The folders the agent may make in `/out` before its copy, of a run that asks for changes, can lose the patch.
const OUTPUT_FOLDERS: u64 = 10_000;

/// What a folder counts of a copy's read limit ([`CopyLimits::max_read`]).
const FOLDER_READ_BYTES: u64 = 512;

/// The most bytes of a run's patch of its changes: a quarter of its `outputBytes`.
pub(crate) fn changes_max_bytes(resolved: &Resolved) -> u64 {
    resolved.limits.output_bytes / 4
}

/// The spec's effort as the run file writes it.
fn runner_effort(effort: Effort) -> SandboxEffort {
    match effort {
        Effort::Low => SandboxEffort::Low,
        Effort::Medium => SandboxEffort::Medium,
        Effort::High => SandboxEffort::High,
        Effort::Xhigh => SandboxEffort::Xhigh,
        Effort::Max => SandboxEffort::Max,
    }
}

/// What one agent container runs: the run's spec and what the policy resolved it into. It is the request of
/// [`AgentContainer`], kept in the container actor's state, from which each create builds the container.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ContainerRequest {
    /// The run's spec: the harness, the prompt, the files and the output schema.
    pub spec: RunSpec,
    /// The policy's answer for it: the image, the mounts, the checkout and the limits.
    pub resolved: Resolved,
    /// The run's own network, which the container joins; none for a request saved before 0.37.0, whose container
    /// keeps no network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<RunNetwork>,
    /// The run token of the run's door, which the agent's run file names with the door at `http://door:8080`; none
    /// for a run without a door, or a request saved before 0.37.0, whose Claude Code starts without one. The agent
    /// gets no part of the real key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_token: Option<String>,
    /// The files of the output store copied into `/in`, one per stored input of the spec, as the run's check found
    /// them (ADR 0104); none for a request saved before 0.37.0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stored: Vec<StoredCopy>,
}

impl ContainerRequest {
    /// The container of `spec`, resolved as `resolved`, on no network, without a door and without stored files.
    pub fn new(spec: RunSpec, resolved: Resolved) -> Self {
        ContainerRequest { spec, resolved, network: None, door_token: None, stored: Vec::new() }
    }
}

/// The own network of a run, which its agent container joins: `internal` and `isolated`, so it has no route out and
/// cannot reach the Docker host, with the label [`RUN_LABEL`] set to the run's address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunNetwork {
    /// The network's name: the run's container's name with `-net`, so no two runs share one.
    pub name: String,
    /// The run's address, the value of its label.
    pub run: String,
}

impl RunNetwork {
    /// The network `name` of the run at the address `run`.
    pub fn new(name: impl Into<String>, run: impl Into<String>) -> Self {
        RunNetwork { name: name.into(), run: run.into() }
    }

    /// The network as the container actor ensures it: internal, isolated and labelled with the run.
    pub(crate) fn spec(&self) -> NetworkSpec {
        let mut spec = NetworkSpec::new(&self.name);
        spec.internal = true;
        spec.isolated = true;
        spec.labels.insert(RUN_LABEL.to_owned(), self.run.clone());
        spec
    }
}

/// The container runtime's pull policy of `pull`.
pub(crate) fn pull_policy(pull: Pull) -> PullPolicy {
    match pull {
        Pull::IfMissing => PullPolicy::IfMissing,
        Pull::Never => PullPolicy::Never,
        Pull::Always => PullPolicy::Always,
    }
}

/// The container job of the agent runs `R`, under `R::CONTAINER_TYPE` (ADR 0097): each actor runs one agent container,
/// a child of its run, built from a [`ContainerRequest`]. A host gets its actor type from
/// [`AgentRuns::containers`](crate::AgentRuns::containers).
///
/// The container has the resolved image, pulled as the policy says, under its runtime when it names one; its run's own
/// network ([`RunNetwork`]) and no other, named `agent` there: the job's [`networks`](ContainerJob::networks), which
/// the container actor ensures before the create and removes after the container, so agent runs need Docker 28 (an
/// older one ends the container `notStarted` with Docker's message); no network for a request saved without one;
/// each mount read-only at its target, whatever its `readOnly` says, and a `bind` mount whose source is not an absolute
/// path refused, so the container ends `failed` as `notStarted`; the limits' CPU and memory, and their time as its
/// timeout; all capabilities dropped, `no_new_privileges`, at most [`PIDS_LIMIT`] processes, and no init process, as
/// the runner is process 1. The image owns its command, `/work` and `/out`.
///
/// Its inputs, written before it starts: `/in/run.json`, a [`RunFile`] of format 1 whose checkout clones from its
/// mount's target, and whose Claude Code runs the model of [`Resolved::llm`](crate::Resolved::llm) (the spec's for a
/// request without one), and which names the run's door, `http://door:8080`, with the request's
/// [`door_token`](ContainerRequest::door_token) when it has one; `/in/instructions/<name>`,
/// `/in/skills/<skill>/<path>` and `/in/<input>`, each the spec's text; and `/in/<name>` of each stored input, copied
/// from the output store by the container actor ([`ContainerRequest::stored`]): a file gone since the run's check, or
/// of another size, ends the container `notStarted`. Its outputs: `/out`, copied into the host's
/// output store at its end, at most 1000 entries and the limits' `outputBytes` bytes; for a run that asks for changes
/// 1002 entries and `outputBytes` plus the patch's `maxBytes` (a quarter of `outputBytes`) plus 64 KiB, so the patch
/// and `end.json` fit when the agent's own files keep within the first limits. The copy keeps Docker's archive order
/// and stops at its limits, so a large `/out` can lose `end.json`. Its root file system stays writable: `/in`, `/out`,
/// `/work` and `/tmp` would each need a writable mount, and
/// [`copy_in`](cicada_containers::ContainerRuntime::copy_in) cannot write into a tmpfs.
///
/// Its version is `R::VERSION` plus [`AGENTS_VERSION`]; one turn may take [`CONTAINER_MAX_TURN`].
pub struct AgentContainer<R> {
    runs: PhantomData<fn() -> R>,
}

impl<R> AgentContainer<R> {
    /// The job of the runs `R`.
    pub fn new() -> Self {
        AgentContainer { runs: PhantomData }
    }
}

impl<R> Default for AgentContainer<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: Runs> fmt::Debug for AgentContainer<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("AgentContainer").field(&R::CONTAINER_TYPE).finish()
    }
}

impl<R: Runs> ContainerJob for AgentContainer<R> {
    const TYPE: &'static str = R::CONTAINER_TYPE;
    const VERSION: u32 = R::VERSION + AGENTS_VERSION;
    const MAX_TURN: Option<Duration> = Some(CONTAINER_MAX_TURN);
    /// The run writes its record, `/cicada/run.json`, under the container's name before the start, and its name is
    /// random, so nothing old is under it.
    const CLEAR_STORE: bool = false;
    type Request = ContainerRequest;

    fn spec(&self, name: &str, request: &ContainerRequest) -> Result<ContainerSpec, String> {
        let resolved = &request.resolved;
        let mut spec = ContainerSpec::new(name, &resolved.image.reference);
        spec.pull = pull_policy(resolved.image.pull);
        spec.runtime.clone_from(&resolved.image.runtime);
        spec.network = match &request.network {
            Some(network) => {
                let mut attachment = NetworkAttachment::new(&network.name);
                attachment.aliases.push(AGENT_ALIAS.to_owned());
                Networking::Attach(vec![attachment])
            }
            None => Networking::None,
        };
        for mount in &resolved.mounts {
            let kind = match mount.kind {
                MountKind::Volume => ContainerMountKind::Volume,
                MountKind::Bind if Path::new(&mount.source).is_absolute() => ContainerMountKind::Bind,
                MountKind::Bind => {
                    return Err(format!(
                        "the bind mount {:?} has the source {:?}, which is not an absolute path",
                        mount.name, mount.source
                    ));
                }
            };
            let mut read_only = Mount::new(kind, &mount.source, &mount.target);
            read_only.read_only = true;
            spec.mounts.push(read_only);
        }
        spec.cpu_millis = Some(resolved.limits.cpu_millis);
        spec.memory_bytes = Some(resolved.limits.memory_bytes);
        spec.drop_all_capabilities = true;
        spec.no_new_privileges = true;
        spec.pids_limit = Some(PIDS_LIMIT);
        spec.init = false;
        Ok(spec)
    }

    fn networks(&self, request: &ContainerRequest) -> Vec<NetworkSpec> {
        request.network.iter().map(RunNetwork::spec).collect()
    }

    fn timeout(&self, request: &ContainerRequest, _settings: Option<Duration>) -> Option<Duration> {
        Some(request.resolved.limits.time)
    }

    fn inputs(&self, _name: &str, request: &ContainerRequest) -> Result<Inputs, String> {
        let spec = &request.spec;
        let harness = match &spec.harness {
            HarnessSpec::ClaudeCode { model, max_turns, effort, models, .. } => {
                // The model the door prices; the spec's only for a request checked before the LLM section.
                let model = match &request.resolved.llm {
                    Some(llm) => Some(llm.model.clone()),
                    None => model.clone(),
                };
                // Only those that the door lets through, whatever a host's own policy left out.
                let resolved = request.resolved.llm.as_ref().map(|llm| &llm.models);
                let models = models.iter().filter(|name| resolved.is_some_and(|known| known.contains_key(*name)));
                let (effort, models) = (effort.map(runner_effort), models.cloned().collect());
                SandboxHarness::ClaudeCode { model, max_turns: *max_turns, effort, models }
            }
            HarnessSpec::Command { argv } => SandboxHarness::Command { argv: argv.clone() },
        };
        let claude_code = matches!(harness, SandboxHarness::ClaudeCode { .. });
        let mut run_file = RunFile::new(harness, &spec.prompt);
        // Only when none are kept, so an agent image that cannot leave them out refuses the run.
        if claude_code && request.resolved.llm.as_ref().is_some_and(|llm| !llm.keep_thoughts) {
            run_file = run_file.without_thoughts();
        }
        if let Some(checkout) = &request.resolved.checkout {
            run_file = run_file.checkout(&checkout.target, &checkout.commit);
        }
        if let Some(schema) = &spec.output_schema {
            run_file = run_file.output_schema(schema.clone());
        }
        if spec.changes {
            run_file = run_file.changes(changes_max_bytes(&request.resolved));
        }
        if let Some(token) = &request.door_token {
            run_file = run_file.door(DOOR_URL, token);
        }
        let run_json = serde_json::to_vec(&run_file).map_err(|e| format!("run.json does not encode: {e}"))?;
        let mut inputs = Inputs::default();
        inputs.files.push(CopyFile::new("/in/run.json", run_json));
        for (name, text) in &spec.instructions {
            inputs.files.push(CopyFile::new(format!("/in/instructions/{name}"), text.as_bytes()));
        }
        for (skill, files) in &spec.skills {
            for (path, text) in files {
                inputs.files.push(CopyFile::new(format!("/in/skills/{skill}/{path}"), text.as_bytes()));
            }
        }
        for (name, text) in &spec.inputs {
            inputs.files.push(CopyFile::new(format!("/in/{name}"), text.as_bytes()));
        }
        inputs.stored.clone_from(&request.stored);
        Ok(inputs)
    }

    fn outputs(&self, request: &ContainerRequest) -> Option<Outputs> {
        let mut outputs = Outputs::new("/out");
        let bytes = request.resolved.limits.output_bytes;
        outputs.limits = if request.spec.changes {
            // The patch, its folder and `end.json` fit whenever the agent's own files and folders keep within the limits.
            let room = changes_max_bytes(&request.resolved).saturating_add(END_ROOM_BYTES);
            let limits = CopyLimits::new(OUTPUT_FILES + 2, bytes.saturating_add(room));
            limits.with_max_read(limits.max_read.saturating_add(OUTPUT_FOLDERS * FOLDER_READ_BYTES))
        } else {
            CopyLimits::new(OUTPUT_FILES, bytes)
        };
        Some(outputs)
    }
}
