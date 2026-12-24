//! The door's container (ADR 0097, part 7): a container job whose actors each run the door of one agent run,
//! beside its agent, [`DoorContainer`].

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use cicada::prelude::JsonSchema;
use cicada_containers::{
    ContainerJob, ContainerSpec, CopyFile, CopyLimits, Inputs, NetworkAttachment, NetworkSpec, Networking, Outputs,
    Tmpfs,
};
use cicada_sandbox::door::{DoorFile, McpServer};
use serde::{Deserialize, Serialize};

use crate::container::{CONTAINER_MAX_TURN, PIDS_LIMIT, RunNetwork, pull_policy};
use crate::egress::EgressEntry;
use crate::llm::ResolvedLlm;
use crate::mcp::ResolvedServer;
use crate::run::{AGENTS_VERSION, END_ROOM, Runs};
use crate::secret::{Secret, SecretStore, read_secret};
use crate::usage::MAX_USAGE_BYTES;

/// The uid the door runs as, whatever its image says: the user `door` of the image's `door` target, who owns `/out`.
const DOOR_UID: u32 = 10001;

/// The name of a door on its run's network, which its image's `--listen door:8080` resolves.
const DOOR_ALIAS: &str = "door";

/// The door's input folder, a tmpfs that holds its secret files.
const IN: &str = "/in";

/// The size of the door's input tmpfs: 1 MiB, the bound of `door.json` and every key together, each counted in whole
/// pages of [`PAGE_BYTES`]. Files over it end the run `notStarted` (`door`) at its `secret` step, naming their size,
/// before the door is asked for.
const IN_BYTES: u64 = 1024 * 1024;

/// A page of the door's in-memory input folder: 4 KiB, the least a file takes there, an empty one too.
const PAGE_BYTES: u64 = 4096;

/// The file of the real key in the input folder, as `door.json` names it.
const KEY_FILE: &str = "key";

/// The door's output folder, which holds its `usage.json`.
const OUT: &str = "/out";

/// The most entries of a door's `/out` that its copy keeps: `usage.json` and room for the door's temporary file.
const OUT_FILES: u32 = 16;

/// The most bytes of a door's `/out` that its copy keeps: 2 MiB, twice what the run reads of `usage.json`.
const OUT_BYTES: u64 = 2 * MAX_USAGE_BYTES as u64;

/// The least stop grace of a door's container: 10 seconds, above the door's own 5 and its last write of `usage.json`.
pub(crate) const DOOR_STOP_GRACE: Duration = Duration::from_secs(10);

/// What one door runs: its run's network, the run token, the run's LLM section, the run's time limit and the hosts of
/// its egress profile. It is the request of [`DoorContainer`], kept in the container actor's state, from which each
/// create builds the container. It holds no key: the container job reads that from the host's secret store at each
/// create.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DoorRequest {
    /// The run's own network, which the door joins as `door`.
    pub network: RunNetwork,
    /// The run token the agent sends as its key.
    pub token: String,
    /// The run's LLM section: the door's image, the upstream, the key's secret, the egress network, the prices, the
    /// betas, the budget and the door's limits; the door's settings alone for a `command` run under a catalog without
    /// an LLM ([`ResolvedLlm::door_only`]).
    pub llm: ResolvedLlm,
    /// The run's time limit.
    #[serde(with = "cicada::time::serde_duration")]
    #[schemars(with = "String")]
    pub time: Duration,
    /// The hosts of the run's egress profile, which the door's proxy lets the agent reach; none by default, and for a
    /// request saved before 0.37.0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub egress: Vec<EgressEntry>,
    /// The run's MCP servers, each with the tools the run may call ([`Resolved::tools`](crate::Resolved::tools)), and
    /// the app's tools ([`Resolved::app`](crate::Resolved::app)) last as the server `app` at the run's own route, which
    /// the door serves at its `/mcp`; none by default, and for a request saved before 0.37.0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp: Vec<ResolvedServer>,
    /// Whether the door has no LLM part, as a `command` run's: its `door.json` has no upstream, key, budget or prices,
    /// and it reads no key secret; only `llm`'s image, egress network and door limits are used. False by default, and
    /// for a request saved before 0.39.0.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub without_llm: bool,
}

impl DoorRequest {
    /// The door of the run on `network` with the token `token`, the section `llm` and the time limit `time`, and no
    /// egress host or MCP server; with the LLM part.
    pub fn new(network: RunNetwork, token: impl Into<String>, llm: ResolvedLlm, time: Duration) -> Self {
        DoorRequest { network, token: token.into(), llm, time, egress: Vec::new(), mcp: Vec::new(), without_llm: false }
    }
}

/// The container job of the doors of the agent runs `R`, under [`R::DOOR_TYPE`](Runs::DOOR_TYPE) (ADR 0097, part 7):
/// each actor runs the door of one Claude Code run, or of a `command` run with an egress profile, a child of its run,
/// built from a [`DoorRequest`]. A host gets its
/// actor type from [`AgentRuns::door`](crate::AgentRuns::door), whose settings name its containers
/// `<prefix>door-<id>`, the agent's prefix followed by `door-` and the run's container id, so an
/// [`OrphanWatch`](cicada_containers::OrphanWatch) or a [`LogArchiver`](cicada_containers::LogArchiver) of the
/// agent's prefix never takes a door.
///
/// The container has the section's image, pulled as it says, under its runtime when it names one; the run's network,
/// as `door`, and the section's egress network, both joined at its create; the user 10001, whatever the image says;
/// the section's door limits; all capabilities dropped, `no_new_privileges`, at most [`PIDS_LIMIT`] processes, and no
/// init process. The image owns its command: the `door` target's entrypoint listens on `door:8080` and writes
/// `/out/usage.json`, so an operator's own image needs both.
///
/// Its inputs are secret files on a tmpfs at `/in` owned by 10001, written at its start and never stored:
/// `/in/door.json`, the door's config with the run token, `keyFile` `key`, the section's server tools as its
/// `serverTools`, the request's egress hosts, and its MCP servers ([`DoorRequest::mcp`]) with their tools and, for one
/// with a secret, `credentialFile` `mcp-<server>.key`; `/in/key`, the real key; and `/in/mcp-<server>.key`, the value
/// of each server's secret trimmed of whitespace at both ends. The keys are read from the host's secret store at each
/// create. A door without the LLM part ([`DoorRequest::without_llm`]) has a `door.json` without `upstream`,
/// `keyFile`, budget, prices or server tools, and no `/in/key`: it reads no key secret. Without a store, without a secret, with a secret that is empty once trimmed, or with files over 1 MiB
/// together, each counted in whole 4 KiB pages, the container ends `failed` as `notStarted`; the run's `secret` step
/// checks the same before it asks for the door. Its outputs: `/out`, copied into the host's output store at its end
/// under its container's name, at most 16 entries and 2 MiB, from which the run reads `usage.json`
/// ([`RunEnd::llm`](crate::RunEnd::llm) and [`RunEnd::egress`](crate::RunEnd::egress)); they go away as the agent's do.
/// Its timeout is the run's time limit plus [`END_ROOM`], as long as the agent may live; its job's network is the
/// run's, which the last container of the run removes.
///
/// Its version is `R::VERSION` plus [`AGENTS_VERSION`]; one turn may take [`CONTAINER_MAX_TURN`].
pub struct DoorContainer<R> {
    secrets: Option<Arc<dyn SecretStore>>,
    runs: PhantomData<fn() -> R>,
}

impl<R> DoorContainer<R> {
    /// The job of the runs `R`, reading the key from `secrets`.
    pub fn new(secrets: Option<Arc<dyn SecretStore>>) -> Self {
        DoorContainer { secrets, runs: PhantomData }
    }
}

impl<R: Runs> fmt::Debug for DoorContainer<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DoorContainer").field("type", &R::DOOR_TYPE).field("secrets", &self.secrets.is_some()).finish()
    }
}

impl<R: Runs> ContainerJob for DoorContainer<R> {
    const TYPE: &'static str = R::DOOR_TYPE;
    const VERSION: u32 = R::VERSION + AGENTS_VERSION;
    const MAX_TURN: Option<Duration> = Some(CONTAINER_MAX_TURN);
    type Request = DoorRequest;

    fn spec(&self, name: &str, request: &DoorRequest) -> Result<ContainerSpec, String> {
        let llm = &request.llm;
        let mut spec = ContainerSpec::new(name, &llm.image.reference);
        spec.pull = pull_policy(llm.image.pull);
        spec.runtime.clone_from(&llm.image.runtime);
        let mut run = NetworkAttachment::new(&request.network.name);
        run.aliases.push(DOOR_ALIAS.to_owned());
        spec.network = Networking::Attach(vec![run, NetworkAttachment::new(&llm.egress_network)]);
        spec.user = Some(DOOR_UID.to_string());
        let mut inputs = Tmpfs::new(IN);
        inputs.size_bytes = Some(IN_BYTES);
        inputs.mode = Some(0o700);
        inputs.uid = Some(DOOR_UID);
        inputs.gid = Some(DOOR_UID);
        spec.tmpfs.push(inputs);
        spec.cpu_millis = Some(llm.door_limits.cpu_millis);
        spec.memory_bytes = Some(llm.door_limits.memory_bytes);
        spec.drop_all_capabilities = true;
        spec.no_new_privileges = true;
        spec.pids_limit = Some(PIDS_LIMIT);
        spec.init = false;
        Ok(spec)
    }

    fn outputs(&self, _request: &DoorRequest) -> Option<Outputs> {
        let mut outputs = Outputs::new(OUT);
        outputs.limits = CopyLimits::new(OUT_FILES, OUT_BYTES);
        Some(outputs)
    }

    fn networks(&self, request: &DoorRequest) -> Vec<NetworkSpec> {
        vec![request.network.spec()]
    }

    fn timeout(&self, request: &DoorRequest, _settings: Option<Duration>) -> Option<Duration> {
        Some(request.time.saturating_add(END_ROOM))
    }

    fn inputs(&self, _name: &str, request: &DoorRequest) -> Result<Inputs, String> {
        let mut inputs = Inputs::default();
        inputs.secret_files = door_files(request, self.secrets.as_deref())?;
        Ok(inputs)
    }
}

/// The file of the MCP server `server`'s credential in the door's input folder.
fn credential_file(server: &str) -> String {
    format!("mcp-{server}.key")
}

/// The secret `name` of `secrets`, or why the door cannot use it: it cannot be read, or it is empty once trimmed of
/// whitespace at both ends.
fn filled_secret(secrets: Option<&dyn SecretStore>, name: &str) -> Result<Secret, String> {
    let secret = read_secret(secrets, name)?;
    if secret.expose().trim_ascii().is_empty() {
        return Err(format!("the secret {name:?} is empty once trimmed of whitespace"));
    }
    Ok(secret)
}

/// The door's secret files for `request`, with the keys read from `secrets`: `door.json`, the LLM key unless the door
/// has no LLM part ([`DoorRequest::without_llm`]), and the key of each MCP server with a secret, trimmed of whitespace
/// at both ends. `Err` naming the secret that cannot be read or is empty once trimmed, which the door would refuse at
/// its start, or the files' size when they are over [`IN_BYTES`] together, each counted in whole pages. The run's
/// `secret` step calls it too, and drops the files.
pub(crate) fn door_files(request: &DoorRequest, secrets: Option<&dyn SecretStore>) -> Result<Vec<CopyFile>, String> {
    let llm = &request.llm;
    let (mut door, mut files) = if request.without_llm {
        (DoorFile::without_llm(&request.token), Vec::new())
    } else {
        let key = filled_secret(secrets, &llm.key_secret)?;
        (llm.door_file(&request.token, KEY_FILE), vec![(KEY_FILE.to_owned(), key.expose().to_vec())])
    };
    door.egress = request.egress.iter().map(EgressEntry::door_host).collect();
    for server in &request.mcp {
        let mut door_server = McpServer::new(&server.name, &server.url);
        if let Some(secret) = &server.secret {
            let file = credential_file(&server.name);
            files.push((file.clone(), filled_secret(secrets, secret)?.expose().trim_ascii().to_vec()));
            door_server = door_server.credential_file(file);
        }
        for tool in &server.tools {
            door_server = door_server.tool(tool);
        }
        door.mcp.push(door_server);
    }
    let door = serde_json::to_vec(&door).map_err(|e| format!("door.json does not encode: {e}"))?;
    files.insert(0, ("door.json".to_owned(), door));
    // Each file takes whole pages of the tmpfs, at least one.
    let size: u64 =
        files.iter().map(|(_, contents)| (contents.len() as u64).div_ceil(PAGE_BYTES).max(1) * PAGE_BYTES).sum();
    if size > IN_BYTES {
        return Err(format!(
            "the door's inputs, door.json and its keys, take {size} bytes in pages of {PAGE_BYTES}, over {IN_BYTES}"
        ));
    }
    let secret_file = |(name, contents): (String, Vec<u8>)| {
        let mut file = CopyFile::new(format!("{IN}/{name}"), contents);
        file.mode = 0o400;
        file
    };
    Ok(files.into_iter().map(secret_file).collect())
}
