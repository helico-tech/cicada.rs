//! The run: a flow under the host's type name, [`AgentRun`], that checks a spec, runs one agent container as its
//! child and answers once with a [`RunEnd`]; [`AgentRuns`] gives a host both of its actor types.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::ActorSystem;
use cicada::store::NodeId;
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowRun, MainReply, PermitNoticeKind, Permits, Placement, PlacementAnswerKind, Request,
    Step, Target, Waited,
};
use cicada_containers::log_reader::LogPlaces;
use cicada_containers::{
    ArchiveSettings, Container, ContainerActor, ContainerEnd, ContainerMsg, ContainerRoutes, ContainerRuntime,
    ContainerSettings, ContainerState, InvalidArchive, LogArchiver, OutputStore, StoredCopy,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::container::{AgentContainer, ContainerRequest, RunNetwork};
use crate::door::{DOOR_STOP_GRACE, DoorContainer, DoorRequest, door_files};
use crate::egress::upstream_host;
use crate::end::{EndReason, RunEnd, clean, read_end};
use crate::inputs::{self, Unchecked};
use crate::llm::ResolvedLlm;
use crate::mcp::ResolvedServer;
use crate::policy::{Author, Limits, PolicyError, Refusal, Resolved, RunPolicy};
use crate::route;
use crate::secret::SecretStore;
use crate::spec::{HarnessSpec, RunSpec, quoted};
use crate::tools::{self, ToolProvider};
use crate::transcript::{self, EventsOnly, MAX_FOLLOWS, Readers, Transcript, TranscriptError};
use crate::usage::{DoorCounts, DoorRead, read_usage};

/// The version of Cicada's part of the contracts of an agent run, its container and its door (ADR 0100): the spec,
/// [`RunEnd`], the container's request and the door's. The three types' version is the host's [`Runs::VERSION`] plus
/// this number, which Cicada raises in the release that changes that part, as it raises `FLOW_VERSION` for flows; both
/// only grow, so the sum does. 0 since the run exists (0.36.0); 1 since 0.36.1, which added the image's
/// [`runtime`](crate::ResolvedImage::runtime) to the resolved run; 2 since 0.36.3, which added the spec's
/// [`changes`](RunSpec::changes) and [`RunEnd::changes`]; 3 since 0.37.0, which added the container request's
/// [`network`](ContainerRequest::network), the resolved run's [`llm`](Resolved::llm), the door's type
/// ([`DoorContainer`] with its [`DoorRequest`]), the reason [`Door`](EndReason::Door), the spec's
/// [`budget`](HarnessSpec::ClaudeCode::budget), [`RunEnd::llm`], the outcome
/// [`BudgetExceeded`](crate::RunOutcome::BudgetExceeded), the spec's [`stored_inputs`](RunSpec::stored_inputs), the
/// limits' [`input_bytes`](Limits::input_bytes), the container request's [`stored`](ContainerRequest::stored) and the
/// reason [`OutputsUnavailable`](EndReason::OutputsUnavailable); 4 since 0.38.0, which added the run's step `forget`
/// and [`RunEnd::door_outputs`]: a node whose code has no `forget`, and would refuse a journal that holds it, stops
/// claiming the three types; 5 since 0.39.0, which gives a `command` run with an egress profile a door without the
/// LLM part, the door's request's [`without_llm`](DoorRequest::without_llm), and adds a Claude Code spec's
/// [`effort`](HarnessSpec::ClaudeCode::effort) and the LLM section's [`key_kind`](crate::ResolvedLlm::key_kind): a node
/// whose code gives a `command` run no door, and would not replay one that has it, cannot read a spec with `effort`,
/// and would read a resolved run with `keyKind` but drop the kind, so that its door sent a subscription's token as
/// `x-api-key` and got 401, stops claiming the three types, which keeps such runs off it; 6 since 0.40.0, which adds a
/// model's step past a prompt size, [`ModelPrices::above`](crate::ModelPrices::above), to the resolved run's prices: a
/// node whose code refuses a resolved run with it, as its `ModelPrices` refuses a field it does not know, stops
/// claiming the three types, so that such a run's claim does not fail on it; 7 since 0.41.0, which raises the default
/// memory of [`DoorLimits`](crate::DoorLimits), a default the contracts name, to 512 MiB.
pub const AGENTS_VERSION: u32 = 7;

/// The time a run waits for its container's end past the run's time limit: 90 minutes, room for two create turns of
/// 35 minutes (a slow pull), the stop's grace and the copy of `/out`.
pub const END_ROOM: Duration = Duration::from_secs(90 * 60);

// The ids of the steps, kept in saved journals: never change them.
pub(crate) const SETUP: &str = "setup";
const CHECK: &str = "check";
const PERMIT: &str = "permit";
const PLACE: &str = "place";
const START: &str = "start";
const END: &str = "end";
const READ: &str = "read";
const STOP: &str = "stop";
const REMOVE: &str = "remove";
const SECRET: &str = "secret";
const DOOR: &str = "door";
const DOOR_STOP: &str = "doorStop";
const DOOR_END: &str = "doorEnd";
const DOOR_REMOVE: &str = "doorRemove";
const DOOR_READ: &str = "doorRead";
const FORGET: &str = "forget";

/// The longest a run waits for its door's end after it sent the door `Stop`: 2 minutes, well past its stop grace.
const DOOR_END_WAIT: Duration = Duration::from_secs(2 * 60);

/// The names of a host's agent runs: the type name of the run, [`AgentRun`], of its container, [`AgentContainer`], and
/// of its door, [`DoorContainer`], with the host's version of all three. A host implements it on a type of its own and
/// names that type in [`AgentRuns`].
///
/// ```
/// use cicada_agents::Runs;
///
/// struct FactoryRuns;
///
/// impl Runs for FactoryRuns {
///     const TYPE: &'static str = "factory.agent-run";
///     const CONTAINER_TYPE: &'static str = "factory.agent-container";
/// }
///
/// assert_eq!(FactoryRuns::DOOR_TYPE, "factory.agent-run.door");
/// ```
pub trait Runs: Send + Sync + 'static {
    /// The type name of the runs.
    const TYPE: &'static str;
    /// The type name of their containers.
    const CONTAINER_TYPE: &'static str;
    /// The type name of their doors; by default [`TYPE`](Self::TYPE) followed by `.door`, joined at compile time, which
    /// fails to compile when the two are longer than 128 bytes: then set it.
    const DOOR_TYPE: &'static str = DoorType::<Self>::NAME;
    /// The version of the host's part of the types, 1 or more; raise it when they are to be taken over by new code.
    /// Each type's version is this plus [`AGENTS_VERSION`].
    const VERSION: u32 = 1;
}

/// The most bytes of the default [`Runs::DOOR_TYPE`].
const MAX_DOOR_TYPE: usize = 128;

/// The default door type of the runs `R`: `R::TYPE` followed by `.door`.
struct DoorType<R: ?Sized>(PhantomData<fn() -> *const R>);

impl<R: Runs + ?Sized> DoorType<R> {
    const JOINED: ([u8; MAX_DOOR_TYPE], usize) = join(R::TYPE, ".door");
    const BYTES: &'static [u8; MAX_DOOR_TYPE] = &Self::JOINED.0;
    const NAME: &'static str = match std::str::from_utf8(Self::BYTES.as_slice().split_at(Self::JOINED.1).0) {
        Ok(name) => name,
        Err(_) => panic!("a type name joined with .door is UTF-8"),
    };
}

/// `first` followed by `second` in a buffer of [`MAX_DOOR_TYPE`] bytes, with their length.
const fn join(first: &str, second: &str) -> ([u8; MAX_DOOR_TYPE], usize) {
    let (first, second) = (first.as_bytes(), second.as_bytes());
    assert!(first.len() + second.len() <= MAX_DOOR_TYPE, "Runs::TYPE with .door is over 128 bytes: set DOOR_TYPE");
    let mut joined = [0; MAX_DOOR_TYPE];
    let mut at = 0;
    while at < first.len() {
        joined[at] = first[at];
        at += 1;
    }
    let mut next = 0;
    while next < second.len() {
        joined[at + next] = second[next];
        next += 1;
    }
    (joined, first.len() + second.len())
}

/// The input of an agent run: the spec and its author, whom the policy checks it for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunRequest {
    /// The spec.
    pub spec: RunSpec,
    /// Who asks for the run.
    pub author: Author,
}

impl RunRequest {
    /// The run of `spec` for `author`.
    pub fn new(spec: RunSpec, author: Author) -> Self {
        RunRequest { spec, author }
    }
}

/// The pools a host gives its runs.
#[derive(Clone, Debug, Default)]
struct Pools {
    permits: Option<Permits>,
    placement: Option<(Placement, Vec<String>)>,
}

/// What a host shares between its agent runs and their containers: the policy, the container runtime, the containers'
/// settings, the output store and the pools. It gives the two actor types to host: [`flow`](Self::flow) and
/// [`containers`](Self::containers); the [`archiver`](Self::archiver) of their containers' logs, which the host runs as a
/// task; and a reader of a run's [`transcript`](Self::transcript) (ADR 0103), also over HTTP with the
/// [`transcript_router`](Self::transcript_router).
///
/// The containers' logs go into the output store without the `delta` events, through the container actor and the
/// archiver alike: each other stdout line, and each stderr line, is kept as it came.
///
/// **Docker 28.** Each run's container joins a network of the run's own, `internal` and `isolated`
/// ([`RunNetwork`](crate::RunNetwork)), so agent runs need Docker 28 or later; the container runtime alone needs 25.
/// On an older Docker a run ends `notStarted` with Docker's message. Each running run holds one bridge network, so
/// Docker's default address pools, about 30 networks, bound the runs one daemon runs at once, unless the operator
/// widens them (`default-address-pools` in `daemon.json`); a run past them ends `notStarted` too. A network left
/// behind carries the label [`RUN_LABEL`](crate::RUN_LABEL): `docker network prune --filter label=cicada.agent-run`.
///
/// ```
/// use std::sync::Arc;
///
/// use cicada_agents::{AgentRuns, Catalog, CatalogConfig, Runs};
/// use cicada_containers::{ContainerSettings, FakeRuntime, MemoryOutputStore};
///
/// struct FactoryRuns;
///
/// impl Runs for FactoryRuns {
///     const TYPE: &'static str = "factory.agent-run";
///     const CONTAINER_TYPE: &'static str = "factory.agent-container";
/// }
///
/// # fn config() -> CatalogConfig { serde_json::from_value(serde_json::json!({"limits": {
/// #     "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
/// #     "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}}})).unwrap() }
/// let runs = AgentRuns::<FactoryRuns>::new(
///     Arc::new(Catalog::new(config())?),
///     Arc::new(FakeRuntime::new()),
///     ContainerSettings::new("agent-")?,
///     Arc::new(MemoryOutputStore::new()),
/// );
/// let node = cicada::runtime::ActorSystem::builder(cicada::store::Store::memory())
///     .host(runs.flow())
///     .host(runs.containers())
///     .host(runs.door());
/// # let _ = node;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct AgentRuns<R> {
    policy: Arc<dyn RunPolicy>,
    runtime: Arc<dyn ContainerRuntime>,
    settings: ContainerSettings,
    outputs: Arc<dyn OutputStore>,
    /// The output store of the containers' logs: `outputs` without the `delta` events.
    events: Arc<dyn OutputStore>,
    pools: Pools,
    /// Where the real keys of the runs' doors are.
    secrets: Option<Arc<dyn SecretStore>>,
    /// The archiver's interval, at which a transcript reader reads the store again.
    interval: Duration,
    /// The places of the transcript readers' follows.
    follows: Arc<Semaphore>,
    runs: PhantomData<fn() -> R>,
}

impl<R: Runs> AgentRuns<R> {
    /// The runs of `R`, checked by `policy`, with their containers on `runtime` under `settings`, whose prefix starts
    /// each container's name, and their `/out` kept in `outputs`. Without pools, a run's container is not pinned: use
    /// one node, or nodes that reach one Docker, as for any container job.
    pub fn new(
        policy: Arc<dyn RunPolicy>,
        runtime: Arc<dyn ContainerRuntime>,
        settings: ContainerSettings,
        outputs: Arc<dyn OutputStore>,
    ) -> Self {
        let events: Arc<dyn OutputStore> = Arc::new(EventsOnly(Arc::clone(&outputs)));
        AgentRuns {
            policy,
            runtime,
            settings,
            outputs,
            events,
            pools: Pools::default(),
            secrets: None,
            interval: ArchiveSettings::new().interval,
            follows: Arc::new(Semaphore::new(MAX_FOLLOWS)),
            runs: PhantomData,
        }
    }

    /// These runs, each holding a permit of `pool` while its container lives (ADR 0091). A run saves its pools at its
    /// start: a run that started before keeps going without.
    pub fn with_permits(mut self, pool: Permits) -> Self {
        self.pools.permits = Some(pool);
        self
    }

    /// These runs, each holding a place of `pool` on a node with every one of `needs` while its container lives, and
    /// pinning its container to that node (ADR 0091). A run saves its pools at its start: a run that started before
    /// keeps going without.
    pub fn with_placement<L: Into<String>>(mut self, pool: Placement, needs: impl IntoIterator<Item = L>) -> Self {
        self.pools.placement = Some((pool, needs.into_iter().map(Into::into).collect()));
        self
    }

    /// These runs, reading the real key of each Claude Code run's door from `store`, by the name its LLM section's
    /// [`key_secret`](crate::ResolvedLlm::key_secret) gives: the run once before its pools, to end `notStarted`
    /// (`door`) without it, and the door's container at each create. Every node that hosts the [`flow`](Self::flow) or
    /// the [`door`](Self::door) needs it.
    pub fn with_secrets(mut self, store: Arc<dyn SecretStore>) -> Self {
        self.secrets = Some(store);
        self
    }

    /// The flow type of the runs, under `R::TYPE`, to host.
    pub fn flow(&self) -> FlowActor<AgentRun<R>> {
        FlowActor::new(AgentRun {
            policy: Arc::clone(&self.policy),
            prefix: self.settings.prefix.clone(),
            outputs: Arc::clone(&self.outputs),
            pools: self.pools.clone(),
            secrets: self.secrets.clone(),
            runs: PhantomData,
        })
    }

    /// The container actor type of the runs, under `R::CONTAINER_TYPE`, to host, with the output store, which gets
    /// the rest of each container's log at its end, without the `delta` events.
    pub fn containers(&self) -> ContainerActor<AgentContainer<R>> {
        ContainerActor::new(AgentContainer::new(), Arc::clone(&self.runtime), self.settings.clone())
            .with_store(Arc::clone(&self.events))
    }

    /// The container actor type of the runs' doors, under `R::DOOR_TYPE`, to host beside
    /// [`containers`](Self::containers): each Claude Code run starts one before its agent and waits up to 2 minutes
    /// for its end after the agent's, so a node without it holds each such run that long. It has the settings of the
    /// runs' containers with the prefix followed by `door-` (`agent-door-3f2a…`), so a watch or an archiver of the
    /// agents' prefix never takes a door, and a stop grace of at least 10 seconds; and the output store, which gets each
    /// door's `/out`, its `usage.json` for the run's end, and the rest of its log at its end. No log archiver: a failed
    /// door's log tail is in its end.
    pub fn door(&self) -> ContainerActor<DoorContainer<R>> {
        let mut settings = self.settings.clone();
        settings.prefix = format!("{}door-", settings.prefix);
        settings.stop_grace = settings.stop_grace.max(DOOR_STOP_GRACE);
        ContainerActor::new(DoorContainer::new(self.secrets.clone()), Arc::clone(&self.runtime), settings)
            .with_store(Arc::clone(&self.outputs))
    }

    /// `routes` with the two container types of the runs, [`containers`](Self::containers) and [`door`](Self::door),
    /// each with its own prefix and output store: the runs' containers are then in `GET /containers` with their names,
    /// and each at `GET /containers/{type}/{key}` (ADR 0132).
    ///
    /// ```
    /// # use cicada_agents::{AgentRuns, Runs};
    /// use cicada_containers::{ContainerRoutes, ContainerRuntime};
    ///
    /// # fn example<R: Runs>(runs: &AgentRuns<R>, runtime: std::sync::Arc<dyn ContainerRuntime>, app: cicada::ActorSystem) {
    /// let routes = runs.add_containers(ContainerRoutes::new(runtime));
    /// // `App::routes(move |system| routes.build(system))`, with `App::project(ContainerJobs)` for the list.
    /// # let _ = routes.build(app);
    /// # }
    /// ```
    pub fn add_containers(&self, routes: ContainerRoutes) -> ContainerRoutes {
        routes.actor(&self.containers()).actor(&self.door())
    }

    /// The [`LogArchiver`] of the runs' containers (those whose label [`PREFIX_LABEL`](cicada_containers::PREFIX_LABEL)
    /// holds the containers' prefix) into the output store, without the `delta` events, under `settings`. The host runs
    /// it as an app task, as for its own containers: a viewer on another node than the run's sees the stored events.
    /// Keeps the settings' [`interval`](ArchiveSettings::interval), at which a transcript reader reads the store again;
    /// without an archiver, the default's 2 seconds. Fails as [`LogArchiver::new`] does.
    pub fn archiver(&mut self, settings: ArchiveSettings) -> Result<LogArchiver, InvalidArchive> {
        let interval = settings.interval;
        let prefix = self.settings.prefix.clone();
        let archiver = LogArchiver::new(Arc::clone(&self.runtime), Arc::clone(&self.events), prefix, settings)?;
        self.interval = interval;
        Ok(archiver)
    }

    /// The transcript of the run `run` (its key) from the event `from_seq` on, on the node `system`; `None` when the run
    /// is absent. Each item is an event line of the run's agent container as it wrote it, each `seq` once and in
    /// order; a line that is not an event is skipped. The stream ends after the run's last event (ADR 0103):
    ///
    /// - **Ended** (the run is done, cancelled or failed): the events of `/out/transcript.jsonl` in the output store,
    ///   whole and without `delta`; without that file, the events of the stored log; then the end. The agent can write
    ///   that file: one over [`MAX_TRANSCRIPT_BYTES`](crate::MAX_TRANSCRIPT_BYTES) (32 MiB) is not read, the events
    ///   come from the stored log, and [`Transcript::oversized_file`] gives the file's size.
    /// - **Running on this node** (the runtime of these runs has its container, whatever its pin): the stored events up
    ///   to the store's cursor, then a follow of the container from that cursor, `delta`s included, each event within a
    ///   moment of its line. A follow that ends is followed again from its last cursor while the container runs; a
    ///   container not yet running (an image still pulling, or created) is looked at again every interval. At most
    ///   [`MAX_FOLLOWS`](crate::MAX_FOLLOWS) readers of these runs follow at once; one past them, or one whose runtime
    ///   cannot follow the log, asks the container for new lines every interval.
    /// - **Running elsewhere:** the stored events, then the store again every interval (the archiver's), so an event
    ///   comes within about two intervals.
    /// - **Not yet running** (in its check, or waiting for a permit or a place): the reader looks again every interval;
    ///   a run that ended without a container gives nothing.
    ///
    /// A line on stdout may be cut (`cut: true`, the runner's line cap): it comes as it is, and only a reader that
    /// starts after the end gets the whole event. The output store, and a log that an older node stored, can hold
    /// `delta`s and stderr lines: the reader never gives them from there.
    ///
    /// **Errors.** The call fails if the key is invalid or the first read of the run fails. The stream retries an
    /// unavailable actors' store, `Unavailable` from the output store, `DaemonUnavailable` from the runtime or a broken
    /// follow after 1, 2, 4, 8 and 16 seconds. The sixth consecutive failure, or any other error at once, is the
    /// stream's last item and frees its follow slot.
    ///
    /// The count resets when a stored or followed line advances the reader, even if filtered out. A successful poll
    /// of the stored log alone also resets it, even when empty. Checking for a missing transcript file, reading a
    /// cursor, reading an empty page before a follow or opening the follow keeps the count.
    pub async fn transcript(
        &self,
        system: &ActorSystem,
        run: &str,
        from_seq: u64,
    ) -> Result<Option<Transcript>, TranscriptError> {
        let address = FlowRun::<AgentRun<R>>::named(run).address().map_err(|e| TranscriptError::Run(e.to_string()))?;
        transcript::read::<R>(self.readers(), system, address, from_seq).await
    }

    /// The router of the runs' transcripts on the node `system`, for the host to merge: one route,
    /// `GET /agent-runs/{R::TYPE}/{key}/transcript`, which serves [`transcript`](Self::transcript) as Server-Sent
    /// Events. The type's name is a literal segment, so the routers of two host types merge without a clash.
    ///
    /// **Auth is the host's.** The router checks nothing, and `App::tokens` does not cover a route a host merges (ADR
    /// 0087). A transcript holds the agent's work and its tools' answers: merge the router only under an auth layer
    /// of the host's that a browser can pass. A browser's `EventSource` sends no `Authorization` header, so that layer
    /// takes a cookie, or the page reads the stream with `fetch`. Listening on loopback is no protection (ADR 0090: DNS
    /// rebinding reaches it). A route of the host's own that calls [`transcript`](Self::transcript) needs the same
    /// auth.
    ///
    /// **The wire.**
    ///
    /// - Each event is `event: event` with `id: <seq>` and the event's line as its `data`, in `seq` order.
    /// - It starts at `?from=<seq>` (1 without it); a `Last-Event-ID` header, which `EventSource` sends when it
    ///   connects again, wins: the stream starts after it.
    /// - When the run's transcript file is over [`MAX_TRANSCRIPT_BYTES`](crate::MAX_TRANSCRIPT_BYTES), one `event:
    ///   notice` with `{"message": …}` and no `id` comes before the events of the stored log. The message is for people
    ///   and may change.
    /// - At the transcript's end comes `event: end` with `{}`, and the response ends. A page closes its `EventSource`
    ///   on it; one that does not connects again about every 3 seconds, reads the transcript again each time, and gets
    ///   `end` at once.
    /// - The reader's error (the stream's last item) is `event: failed` with `{"message": …}`, and the response ends,
    ///   so `EventSource` connects again from its last `id`. A failed lookup of the run in the actors' store is a
    ///   `200` with that one event. The message names only the kind of failure, never the error's own text, which can
    ///   name a store's bucket or database: `the output store failed`, `the container runtime failed`, `the follow of
    ///   the container's log failed`, `the actors' store failed` or `the run could not be read`, each followed by
    ///   `; see the node's log`. The messages are for people and may change: a page does not match on them. The route
    ///   logs the error itself with the run type and the run's address, once per `failed` event: at `warn` when the
    ///   actors' store is unavailable, at `error` otherwise. [`transcript`](Self::transcript) still gives the
    ///   [`TranscriptError`](crate::TranscriptError) with its text.
    /// - A key that does not decode (`%FF`), one the run type refuses (`.`) and an absent run are `404` with the
    ///   problem type `not-found`; a `from` or a `Last-Event-ID` that is not a whole number is `400` `bad-request`.
    ///   Both bodies are a [`Problem`](cicada::api::Problem) as `application/problem+json`. The key is decoded once,
    ///   as on `/actors/{type}/{key}`.
    /// - A comment `keep-alive` follows each 15 seconds without output, with `Cache-Control: no-cache` and
    ///   `X-Accel-Buffering: no`, as on `GET /changes`.
    ///
    /// An event's text comes from the agent (tool answers, web pages): a page shows it as plain text. The router shares
    /// the readers' cap of [`MAX_FOLLOWS`](crate::MAX_FOLLOWS) follows with [`transcript`](Self::transcript): a viewer
    /// past it asks the container for new lines every interval. A response that ends, a client that goes away included,
    /// drops its reader and frees its follow. The router copies the interval of the readers when it is built: call
    /// [`archiver`](Self::archiver) first.
    ///
    /// ```
    /// # use std::sync::Arc;
    /// # use cicada_agents::{AgentRuns, Catalog, CatalogConfig, Runs};
    /// # use cicada_containers::{ArchiveSettings, ContainerSettings, FakeRuntime, MemoryOutputStore};
    /// use axum::extract::Request;
    /// use axum::http::{StatusCode, header};
    /// use axum::middleware::{self, Next};
    /// use axum::response::Response;
    /// use cicada::runtime::ActorSystem;
    /// use cicada::store::Store;
    ///
    /// # struct FactoryRuns;
    /// # impl Runs for FactoryRuns {
    /// #     const TYPE: &'static str = "factory.agent-run";
    /// #     const CONTAINER_TYPE: &'static str = "factory.agent-container";
    /// # }
    /// # fn is_session(_cookie: &axum::http::HeaderValue) -> bool { true }
    /// /// The host's own check of a browser's session cookie.
    /// async fn signed_in(request: Request, next: Next) -> Result<Response, StatusCode> {
    ///     match request.headers().get(header::COOKIE) {
    ///         Some(cookie) if is_session(cookie) => Ok(next.run(request).await),
    ///         _ => Err(StatusCode::UNAUTHORIZED),
    ///     }
    /// }
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # fn config() -> CatalogConfig { serde_json::from_value(serde_json::json!({"limits": {
    /// #     "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
    /// #     "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}}})).unwrap() }
    /// let mut runs = AgentRuns::<FactoryRuns>::new(
    ///     Arc::new(Catalog::new(config())?),
    ///     Arc::new(FakeRuntime::new()),
    ///     ContainerSettings::new("agent-")?,
    ///     Arc::new(MemoryOutputStore::new()),
    /// );
    /// // First: the router copies the archiver's interval.
    /// let archiver = runs.archiver(ArchiveSettings::new())?;
    /// let system =
    ///     ActorSystem::builder(Store::memory()).host(runs.flow()).host(runs.containers()).host(runs.door()).build();
    /// let transcripts = runs.transcript_router(&system).route_layer(middleware::from_fn(signed_in));
    /// // With an `App`: `.http(move |router, system| router.merge(runs.transcript_router(system).route_layer(…)))`.
    /// # let _ = (archiver, transcripts);
    /// # Ok(())
    /// # }
    /// ```
    pub fn transcript_router(&self, system: &ActorSystem) -> axum::Router {
        route::router::<R>(self.readers(), system.clone())
    }

    /// The router of the app's own tools for these runs, for the host to merge: one route,
    /// `POST /agent-runs/{R::TYPE}/{key}/mcp`, which serves `provider`'s tools as MCP over streamable HTTP (versions
    /// `2025-06-18` and `2025-03-26`) to the door of the run `key`, behind the secret `secret` of the store of
    /// [`with_secrets`](Self::with_secrets): call that first. The run's door reaches it as one more MCP server, named
    /// `app`; the router does not use the actor system, and does not look the run up.
    ///
    /// **The secret is its auth.** At each request the router reads `secret` from the store and trims it at both ends.
    /// A store that fails, has no such secret, or holds one under 32 characters makes it answer `503`, logged with the
    /// cause and never the value, at most once a minute; without [`with_secrets`](Self::with_secrets) it answers every
    /// request `503` and logs an error when built. It also logs an error when built for a secret's name that
    /// [`FolderSecrets`](crate::FolderSecrets) would refuse; with `FolderSecrets` the store's own read then refuses it,
    /// so each request gets `503`, while a store of the host's that takes the name serves as usual. Otherwise a request
    /// needs `Authorization: Bearer <secret>`, compared in constant time, or gets `401`. `App::tokens` does not cover a
    /// route a host merges (ADR 0087), and the door cannot sign in to the host's own auth: merge the router outside
    /// that layer. Whoever holds the secret can call any of the provider's tools as any run, so give it to the nodes
    /// that host the runs and to nobody else; at least 32 random characters, such as `openssl rand -hex 32`.
    ///
    /// **The wire.** JSON answers only, no session and no stream. `initialize` answers the version asked when it is one
    /// of the two, else `2025-06-18`; `ping` answers `{}`; `tools/list` lists all of the provider's tools (the door
    /// lists only the run's); `tools/call` calls a tool of the provider with the run's address from the path, the key
    /// decoded once, and answers its value as a text content (a string as it is, another value as JSON), with the value
    /// as `structuredContent` when it is an object, or its error with `isError: true` and the error's text. A tool the
    /// provider does not have is the JSON-RPC error `-32602`, another method `-32601`, and a notification is `202`. A
    /// method other than `POST` is `405` and a body over 4 MiB `413`; a request whose `MCP-Protocol-Version` it does
    /// not speak is answered by its method, as if the header were absent. A key the run type refuses is `404`: one that
    /// is not UTF-8 once decoded, is empty, or is `.` or `..`, the rules of
    /// [`ActorAddress::of`](cicada::ActorAddress::of); the router looks no run up, so any other key is taken.
    ///
    /// ```
    /// # use std::sync::Arc;
    /// # use async_trait::async_trait;
    /// # use cicada_agents::{AgentRuns, Catalog, CatalogConfig, FolderSecrets, Runs, ToolCall, ToolDef, ToolError,
    /// #     ToolProvider};
    /// # use cicada_containers::{ContainerSettings, FakeRuntime, MemoryOutputStore};
    /// # use serde_json::Value;
    /// # struct FactoryRuns;
    /// # impl Runs for FactoryRuns {
    /// #     const TYPE: &'static str = "factory.agent-run";
    /// #     const CONTAINER_TYPE: &'static str = "factory.agent-container";
    /// # }
    /// # struct Orders;
    /// # #[async_trait]
    /// # impl ToolProvider for Orders {
    /// #     fn tools(&self) -> Vec<ToolDef> { Vec::new() }
    /// #     async fn call(&self, _: ToolCall) -> Result<Value, ToolError> { Ok(Value::Null) }
    /// # }
    /// # fn config() -> CatalogConfig { serde_json::from_value(serde_json::json!({"limits": {
    /// #     "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
    /// #     "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}}})).unwrap() }
    /// let runs = AgentRuns::<FactoryRuns>::new(
    ///     Arc::new(Catalog::new(config())?),
    ///     Arc::new(FakeRuntime::new()),
    ///     ContainerSettings::new("agent-")?,
    ///     Arc::new(MemoryOutputStore::new()),
    /// )
    /// .with_secrets(Arc::new(FolderSecrets::new("/run/secrets")));
    /// let tools = runs.tools_router(Arc::new(Orders), "app-tools");
    /// // With an `App`, the provider built with the system and merged outside the host's sign-in layer:
    /// // `.http(move |router, system| router.merge(runs.tools_router(Arc::new(Orders::new(system)), "app-tools")))`.
    /// # let _ = tools;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn tools_router(&self, provider: Arc<dyn ToolProvider>, secret: impl Into<String>) -> axum::Router {
        tools::router::<R>(provider, secret.into(), self.secrets.clone())
    }

    /// What the transcript readers share, with the interval of now.
    fn readers(&self) -> Readers {
        Readers {
            places: LogPlaces {
                runtime: Arc::clone(&self.runtime),
                store: Some(Arc::clone(&self.events)),
                interval: self.interval,
                follows: Arc::clone(&self.follows),
            },
            outputs: Arc::clone(&self.outputs),
            prefix: self.settings.prefix.clone(),
        }
    }
}

/// An agent run of the runs `R`, under `R::TYPE` (ADR 0097): a flow whose input is a [`RunRequest`] and whose output is
/// a [`RunEnd`]. Host it with [`AgentRuns::flow`]; start a run with `FlowRun::<AgentRun<R>>::named(key).start(…)`.
///
/// Its steps: `setup` saves the host's pools and a random container id of 32 hex digits, so a host that changes its
/// pools, or a run key used again, changes no running run; `check` runs the spec's own check, then the policy, then its
/// own rules of the LLM section, the egress profile and the MCP servers, and saves the answer: the section of a
/// `command` spec without an egress profile is dropped, unchecked, and a `claudeCode` spec without one is refused
/// (`llm.missing`), as is a `claudeCode` spec, or a `command` spec with a profile, whose section fails
/// [`ResolvedLlm::check`](crate::ResolvedLlm::check) (`llm.invalid`), or whose profile has a host its door would
/// refuse, or the upstream's host (`egress.invalid`), and a `command` spec with a profile and no section, whose door
/// takes its settings from it (`egress.door`); a section without an LLM
/// ([`ResolvedLlm::door_only`](crate::ResolvedLlm::door_only)) does for a `command` spec; then a `claudeCode` spec
/// whose MCP servers ([`Resolved::tools`](crate::Resolved::tools)) the catalog's rules refuse, or whose app tools
/// ([`Resolved::app`](crate::Resolved::app)) the app section's rules refuse (`tool.invalid`), while a `command` spec
/// has both dropped, unchecked, the policy's marks kept, so its door serves no tools. A refusal answers `refused`, and
/// a policy that cannot answer `notStarted` (`policyUnavailable`), without a retry, as the caller retries a run. A run
/// whose check was saved before 0.37.0 keeps it: no section, and its run file names the spec's model.
///
/// **Stored inputs** (ADR 0104). Between the spec's own check and the policy, the check lists each key a stored input
/// ([`RunSpec::stored_inputs`]) names, once: the key starts with the runs' prefix (the containers' settings') and its
/// listing has the record `/cicada/run.json` of at most 64 KiB, read capped as `end.json` is, that parses with `format`
/// 1 (else `input.outputs`), and the file under `/out` (else `input.missing`). After the run's rules of what the policy
/// resolved, the stored inputs' sizes from the listings add up to at most the run's
/// [`input_bytes`](Limits::input_bytes) (`input.size`); each brings the part `input <name>` to the `private` and
/// `untrusted` marks its producer's record holds, never to `exit`, and the run checks the marks again (`trifecta`). The
/// run, not the policy, builds the copies ([`ContainerRequest::stored`]), saved with the check, from which `start`
/// takes them. Once the check resolves, the run writes its record, `{"format": 1, "marks": …}` with its
/// [`marks`](Resolved::marks) and those its stored inputs brought, under its outputs key, so a later run can name its
/// outputs; `copy_out` stores only paths under `/out`, so an agent cannot write it, and a host that lists a run's files
/// sees it. A store that cannot answer, there or in the listings, answers `notStarted` (`outputsUnavailable`), without
/// a retry, naming the key in [`RunEnd::outputs`], as a write that answered an error may have landed. Runs have no
/// owner: any author the policy lets in may name any run's outputs. A run whose check was saved before 0.37.0 writes no
/// record, so its outputs cannot be named.
///
/// A `claudeCode` run with a section has a door ([`DoorContainer`]): `secret` reads the section's key secret and the
/// secret of each of its MCP servers that has one, the app's included, once from the host's [`SecretStore`]
/// ([`AgentRuns::with_secrets`]), without keeping them, and saves a random run token; without a store, without a
/// secret, with one that is empty once trimmed of whitespace, or on the store's error the run answers `notStarted`
/// (`door`), naming the secret and the error, before any pool is asked, and so it does, naming their size, when the
/// door's files would be over 1 MiB, each counted in whole 4 KiB pages. A run set up before 0.37.0 has no door. A
/// `command` run with an egress profile has a door too, without the LLM part ([`DoorRequest::without_llm`]): the
/// section gives it only its image, egress network and limits, `secret` reads no key secret and saves only the token,
/// and the door serves only its proxy, which the program reaches by the proxy variables the runner sets; its end has
/// [`RunEnd::egress`], [`RunEnd::door_outputs`] and an [`RunEnd::llm`] without requests, and cannot be
/// `budgetExceeded`.
///
/// With pools, `permit` and `place` take a permit and a place; one not granted answers `notStarted` (`pool`), after the
/// permit's release when the place is not granted. For a run with a door, `door` creates and starts it as the run's
/// child, pinned to the place's node when there is one, with the hosts of the saved check's egress profile
/// ([`DoorRequest::egress`]), and goes on without waiting for it to be up;
/// the door also gets the saved check's MCP servers ([`DoorRequest::mcp`]), and its app tools
/// ([`Resolved::app`](crate::Resolved::app)) as the server `app` at `<url>/agent-runs/<R::TYPE>/<key>/mcp`, the run's
/// own route of [`AgentRuns::tools_router`], the URL's trailing `/` dropped and the run's key percent-encoded, with the
/// app's secret read as a server's. `start` creates the container as the run's child, pinned so too, on the run's own
/// network, named after the container with `-net`, and for a run with a door with the token `secret` saved, which the
/// agent's run file names with the door ([`ContainerRequest::door_token`]); and `end` waits for its end, at most the
/// time limit plus [`END_ROOM`]: past it the run answers `failed` (`noEnd`). Then, for a run with a door, `doorStop`
/// stops the door and `doorEnd` waits for its end at most 2 minutes, going on without it; `doorRead` reads the door's
/// `/out/usage.json` from the output store, at most 1 MiB, a store error tried three times, a second apart. A file that
/// is missing (as when the door's end did not come), too large, not a door's usage or of another `format` than 1 leaves
/// the run's end without its `llm`, and is logged once as a warning. `read` reads `/out/end.json` and
/// `/out/result.json` from the output store and decides the outcome. A door that ended by itself (`exited`, `failed` or
/// `timedOut`) makes a run whose agent ended otherwise than `completed` or `notStarted` answer `failed` (`door`), with
/// the door's code, kind, message and log tail, and the agent's outputs, usage, session, model, `lastSeq` and changes.
/// Then the door's usage goes into the end ([`RunEnd::llm`]), with what its proxy did ([`RunEnd::egress`]): the tunnels
/// and the refused names, when the door wrote them, and its MCP calls per tool ([`RunEnd::mcp`]); when the usage says
/// `budgetExceeded`, a `failed` (`programFailed`) or `invalidOutput` end answers `budgetExceeded` instead, with every
/// other field kept but its `reason`. Every end after the `door` request names the door's outputs key
/// ([`RunEnd::door_outputs`]). Then `remove` removes the container and `doorRemove` the door; the run's network
/// goes with the container of a run without a door, else with whichever of the two is removed last. The place and the
/// permit are given back, and the run answers. It never retries.
///
/// A cancelled run ends cancelled, as every flow does: its cleanup stops the container and the door when their start
/// was sent and their end had not come, waits for the container's end as long as the main wait does and for the door's
/// 2 minutes, so the pools are held while they run, then removes both and gives back the place and the permit. A run
/// that had not asked for its agent container, cancelled or whose main code failed for good, then removes its record as
/// the cleanup's last step, `forget`; a failed remove is logged as below, and the cleanup still ends well. A run that
/// asked for it leaves the record with the container's outputs. A cancel that comes after the main code saved its own
/// `forget` and before the run answered runs `forget` again in the cleanup, which is harmless, as a remove of an empty
/// key succeeds; when the first remove had failed, the key is then only logged, as no end names it.
///
/// **No record of a run that does not start.** A run that ends `notStarted` (`door` or `pool`) before it asks for its
/// container removes its outputs key, which holds only its record, as the last step of that path: `forget`, whose
/// result is saved. When the store fails the remove, the step logs the store's error at `warn` with the run's address,
/// and the end names the key in [`outputs`](RunEnd::outputs), for a host that deletes by it; the run keeps its own
/// reason. One leak stays: a `check` step run again after a crash, whose earlier attempt wrote the record, and that now
/// answers `refused` or `notStarted` (`policyUnavailable`), names no key. A run whose container was not made ends
/// `notStarted` (`container`) naming the key, and removes nothing: the container actor's removal lets its output
/// retention delete the key, which may also hold log lines of the container.
///
/// Its version is `R::VERSION` plus [`AGENTS_VERSION`].
pub struct AgentRun<R> {
    policy: Arc<dyn RunPolicy>,
    prefix: String,
    outputs: Arc<dyn OutputStore>,
    pools: Pools,
    secrets: Option<Arc<dyn SecretStore>>,
    runs: PhantomData<fn() -> R>,
}

impl<R: Runs> fmt::Debug for AgentRun<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentRun").field("type", &R::TYPE).field("prefix", &self.prefix).finish_non_exhaustive()
    }
}

/// What a run saves at its start: its container's random id, the host's pools of that moment, whether it may have a
/// door, and whether it reads its door's usage: each false for a run set up by code without it, which replays as it
/// started.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Setup {
    pub(crate) container: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    permits: Option<Permits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placement: Option<Placement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    needs: Vec<String>,
    #[serde(default)]
    door: bool,
    #[serde(default)]
    usage: bool,
}

/// The saved result of the `secret` step: the run token, and why the secret could not be read, if it could not. The
/// secret itself is never saved.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DoorSecret {
    token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    missing: Option<String>,
}

impl DoorSecret {
    /// Makes a run token and builds the door's files of `request` with it, reading its secrets from `store`, then
    /// drops them: `missing` says why they could not be built, a secret that cannot be read or files too large.
    fn read(store: Option<&dyn SecretStore>, mut request: DoorRequest) -> DoorSecret {
        let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        request.token.clone_from(&token);
        let missing = door_files(&request, store).err().map(|why| clean(&why));
        DoorSecret { token, missing }
    }
}

/// The saved result of the `forget` step: whether the output store removed the run's outputs key, its record with it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Forgot {
    removed: bool,
}

/// The saved answer of the check: with the resolved run, the copies of its stored inputs, none in a check saved
/// before 0.37.0.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Checked {
    Resolved {
        resolved: Box<Resolved>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        stored: Vec<StoredCopy>,
    },
    Refused {
        refusal: Refusal,
    },
    Unavailable {
        message: String,
    },
    OutputsUnavailable {
        message: String,
    },
}

/// Where a run's check finds the stored inputs and keeps its record: the output store, the runs' prefix and the run's
/// own outputs key.
struct StoredListing<'a> {
    store: &'a dyn OutputStore,
    prefix: &'a str,
    key: &'a str,
}

impl Checked {
    /// The spec's own check; then its stored inputs' keys and files; then the policy's check and the run's own rules
    /// of what it resolved; then the stored inputs' size and marks; then the run's record, once it resolves.
    async fn of(policy: &dyn RunPolicy, outputs: StoredListing<'_>, spec: &RunSpec, author: &Author) -> Checked {
        if let Err(refusal) = spec.check() {
            return Checked::Refused { refusal };
        }
        let found = match inputs::find(outputs.store, outputs.prefix, spec).await {
            Ok(found) => found,
            Err(Unchecked::Refused(refusal)) => {
                return Checked::Refused { refusal: Refusal::new(refusal.rule, clean(&refusal.message)) };
            }
            Err(Unchecked::Unavailable(why)) => return Checked::OutputsUnavailable { message: clean(&why) },
        };
        let mut resolved = match policy.check(spec, author).await {
            Ok(resolved) => match Checked::llm(spec, resolved) {
                Checked::Resolved { resolved, .. } => match Checked::tools(spec, resolved) {
                    Checked::Resolved { resolved, .. } => resolved,
                    other => return other,
                },
                other => return other,
            },
            Err(PolicyError::Refused(refusal)) => {
                return Checked::Refused { refusal: Refusal::new(clean(&refusal.rule), clean(&refusal.message)) };
            }
            Err(PolicyError::Unavailable(why)) => return Checked::Unavailable { message: clean(&why) },
        };
        let stored = match inputs::apply(&found, &mut resolved) {
            Ok(stored) => stored,
            Err(refusal) => return Checked::Refused { refusal: Refusal::new(refusal.rule, clean(&refusal.message)) },
        };
        if let Err(why) = inputs::write_record(outputs.store, outputs.key, &resolved.marks).await {
            return Checked::OutputsUnavailable { message: clean(&why) };
        }
        Checked::Resolved { resolved, stored }
    }

    /// The run's own rule of the policy's MCP servers and app tools: a `command` spec has both dropped, unchecked, so
    /// its door serves no tools and its `secret` step reads no tool's secret, the marks kept; for a `claudeCode` spec
    /// each server passes the catalog's rules, the reserved name `app` included, and is given once, and the app's
    /// tools pass the app section's (`tool.invalid`), as the door would refuse its config otherwise.
    fn tools(spec: &RunSpec, mut resolved: Box<Resolved>) -> Checked {
        if matches!(spec.harness, HarnessSpec::Command { .. }) {
            resolved.tools.clear();
            resolved.app = None;
            return Checked::Resolved { resolved, stored: Vec::new() };
        }
        let mut names = std::collections::BTreeSet::new();
        for server in &resolved.tools {
            let why = match server.check() {
                Ok(()) if names.insert(&server.name) => continue,
                Ok(()) => format!("server {}: given twice", quoted(&server.name)),
                Err(why) => why,
            };
            return Checked::Refused { refusal: Refusal::new("tool.invalid", clean(&why)) };
        }
        if let Some(Err(why)) = resolved.app.as_ref().map(ResolvedServer::check_app) {
            return Checked::Refused { refusal: Refusal::new("tool.invalid", clean(&why)) };
        }
        Checked::Resolved { resolved, stored: Vec::new() }
    }

    /// The run's own rules of the policy's LLM section and egress profile, whatever the policy: a `command` spec
    /// without a profile has its section dropped, unchecked, so its run gets no door; a `claudeCode` spec needs one
    /// (`llm.missing`); a section of either that has one passes its check, a `command` spec's one without an LLM the
    /// check of the door's settings alone (`llm.invalid`); a profile's hosts are ones
    /// its door accepts, none the upstream's (`egress.invalid`); and a `command` spec with a profile needs a section
    /// for its door's settings (`egress.door`).
    fn llm(spec: &RunSpec, mut resolved: Resolved) -> Checked {
        let command = matches!(spec.harness, HarnessSpec::Command { .. });
        if command && resolved.egress.is_none() {
            resolved.llm = None;
            return Checked::Resolved { resolved: Box::new(resolved), stored: Vec::new() };
        }
        match &resolved.llm {
            None if !command => {
                let message = "a claudeCode spec needs an LLM section, and the policy answered none";
                return Checked::Refused { refusal: Refusal::new("llm.missing", message) };
            }
            Some(llm) => {
                let checked = if command { llm.check_for_command() } else { llm.check() };
                if let Err(error) = checked {
                    return Checked::Refused { refusal: Refusal::new("llm.invalid", clean(&error.message)) };
                }
            }
            None => {}
        }
        if let Some(egress) = &resolved.egress {
            // One rule for every profile: the LLM upstream's host is refused, though a command run's door has none.
            let upstream = resolved.llm.as_ref().and_then(|llm| upstream_host(&llm.upstream));
            if let Err(why) = egress.hosts.iter().try_for_each(|entry| entry.check(upstream.as_deref())) {
                let message = format!("egress profile {}: {why}", quoted(&egress.profile));
                return Checked::Refused { refusal: Refusal::new("egress.invalid", clean(&message)) };
            }
            if resolved.llm.is_none() {
                let message = format!(
                    "egress profile {}: a command run reaches it through a door, and the policy answered no settings \
                     for one (the catalog's `door` section)",
                    quoted(&egress.profile)
                );
                return Checked::Refused { refusal: Refusal::new("egress.door", clean(&message)) };
            }
        }
        Checked::Resolved { resolved: Box::new(resolved), stored: Vec::new() }
    }
}

/// How long a run waits for its container's end.
fn end_deadline(limits: &Limits) -> Duration {
    limits.time.saturating_add(END_ROOM)
}

/// The wire name of a pool's answer, such as `refused`.
fn kind_name(kind: impl Serialize) -> String {
    serde_json::to_value(kind).ok().and_then(|value| value.as_str().map(str::to_owned)).unwrap_or_default()
}

impl<R: Runs> AgentRun<R> {
    /// The container of the run's `setup`.
    fn container(setup: &Setup) -> Container<AgentContainer<R>> {
        Container::named(setup.container.clone())
    }

    /// The door of the run's `setup`, keyed as its container.
    fn door(setup: &Setup) -> Container<DoorContainer<R>> {
        Container::named(setup.container.clone())
    }

    /// The LLM section of a run that has a door, and whether its door has no LLM part: one set up with doors, with a
    /// section, of a `claudeCode` spec, or of a `command` spec with an egress profile, whose door has no LLM part.
    fn door_llm(setup: &Setup, spec: &RunSpec, resolved: &Resolved) -> Option<(ResolvedLlm, bool)> {
        let llm = resolved.llm.clone().filter(|_| setup.door)?;
        match (&spec.harness, &resolved.egress) {
            (HarnessSpec::ClaudeCode { .. }, _) => Some((llm, false)),
            (HarnessSpec::Command { .. }, Some(_)) => Some((llm, true)),
            (HarnessSpec::Command { .. }, None) => None,
        }
    }

    /// Stops the run's door, when it has one, and waits for its end, at most [`DOOR_END_WAIT`]; `None` when it has none
    /// or its end did not come, which is logged once.
    async fn stop_door(
        step: &mut Step,
        setup: &Setup,
        door: Option<&Request<ContainerEnd>>,
    ) -> Result<Option<ContainerEnd>, HandlerError> {
        let Some(door) = door else { return Ok(None) };
        step.send(DOOR_STOP, &Self::door(setup), ContainerMsg::Stop).await?;
        match step.wait_timeout(DOOR_END, door, DOOR_END_WAIT).await? {
            Waited::Received(end) => Ok(Some(end)),
            Waited::TimedOut => {
                if !step.replaying() {
                    tracing::warn!(run = %step.address(), "the door's end did not come within 2 minutes of its stop");
                }
                Ok(None)
            }
        }
    }

    /// Reads the usage of the run's door, what its proxy did and its MCP calls, when it has one and was set up to read
    /// it, from the door's outputs in `store`; `None` when it has none, or when the file could not be read, which is
    /// logged once.
    async fn read_door_usage(
        step: &mut Step,
        setup: &Setup,
        door: bool,
        store: &Arc<dyn OutputStore>,
        outputs: String,
    ) -> Result<Option<DoorCounts>, HandlerError> {
        if !(door && setup.usage) {
            return Ok(None);
        }
        let store = Arc::clone(store);
        let read: DoorRead = step
            .run(DOOR_READ, |_key| async move { Ok::<_, HandlerError>(read_usage(&*store, &outputs).await) })
            .await?;
        match read {
            DoorRead::Read { usage, egress, mcp } => Ok(Some(DoorCounts { usage, egress, mcp })),
            DoorRead::Unread { why } => {
                if !step.replaying() {
                    tracing::warn!(run = %step.address(), %why, "the door's usage could not be read");
                }
                Ok(None)
            }
        }
    }

    /// Removes the agent's container, then the door when the run has one.
    async fn remove(step: &mut Step, setup: &Setup, door: bool) -> HandlerResult {
        step.send(REMOVE, &Self::container(setup), ContainerMsg::Remove).await?;
        if door {
            step.send(DOOR_REMOVE, &Self::door(setup), ContainerMsg::Remove).await?;
        }
        Ok(())
    }

    /// The step `forget`: removes the run's outputs key `outputs` from `store`, which holds only its record before the
    /// run asks for its container. A failure is logged at `warn` with the run's address and gives the key back, for the
    /// end to name in `outputs`; `None` once removed.
    async fn forget(
        step: &mut Step,
        store: &Arc<dyn OutputStore>,
        outputs: &str,
    ) -> Result<Option<String>, HandlerError> {
        let (store, key, run) = (Arc::clone(store), outputs.to_owned(), step.address().clone());
        let forgot: Forgot = step
            .run(FORGET, |_key| async move {
                match store.remove(&key).await {
                    Ok(()) => Ok::<_, HandlerError>(Forgot { removed: true }),
                    Err(error) => {
                        tracing::warn!(
                            %run,
                            outputs = %key,
                            %error,
                            "the output store failed to remove the run's record"
                        );
                        Ok(Forgot { removed: false })
                    }
                }
            })
            .await?;
        Ok((!forgot.removed).then(|| outputs.to_owned()))
    }

    /// Gives back what the run holds: the place, then the permit.
    async fn give_back(step: &mut Step, setup: &Setup) -> HandlerResult {
        if setup.placement.is_some() {
            step.release(PLACE).await?;
        }
        if setup.permits.is_some() {
            step.release(PERMIT).await?;
        }
        Ok(())
    }
}

impl<R: Runs> Flow for AgentRun<R> {
    const TYPE: &'static str = R::TYPE;
    const VERSION: u32 = R::VERSION + AGENTS_VERSION;
    type Input = RunRequest;
    type Output = RunEnd;

    async fn run(&self, step: &mut Step, request: RunRequest) -> Result<RunEnd, HandlerError> {
        let pools = self.pools.clone();
        let setup: Setup = step
            .run(SETUP, |_key| async move {
                let (placement, needs) = pools.placement.unzip();
                Ok::<_, HandlerError>(Setup {
                    container: uuid::Uuid::new_v4().simple().to_string(),
                    permits: pools.permits,
                    placement,
                    needs: needs.unwrap_or_default(),
                    door: true,
                    usage: true,
                })
            })
            .await?;
        // The container's name, also the key of its outputs; its network is named after it, so no two runs share one.
        let outputs = format!("{}{}", self.prefix, setup.container);
        let (policy, store, prefix) = (Arc::clone(&self.policy), Arc::clone(&self.outputs), self.prefix.clone());
        let (spec, author, key) = (request.spec.clone(), request.author.clone(), outputs.clone());
        let checked: Checked = step
            .run(CHECK, |_key| async move {
                let outputs = StoredListing { store: &*store, prefix: &prefix, key: &key };
                Ok::<_, HandlerError>(Checked::of(&*policy, outputs, &spec, &author).await)
            })
            .await?;
        let (resolved, stored) = match checked {
            Checked::Resolved { resolved, stored } => (*resolved, stored),
            Checked::Refused { refusal } => return Ok(RunEnd::refused(refusal)),
            Checked::Unavailable { message } => return Ok(RunEnd::not_started(EndReason::PolicyUnavailable, message)),
            Checked::OutputsUnavailable { message } => {
                // The record's write may have landed and answered an error: the end names the key.
                let end = RunEnd::not_started(EndReason::OutputsUnavailable, message);
                return Ok(RunEnd { outputs: Some(outputs), ..end });
            }
        };
        let network = RunNetwork::new(format!("{outputs}-net"), step.address().as_str());
        // From the saved check, so every replay gives the door the same hosts and servers; its token comes next.
        let run_name = step.address().name();
        let mut door_request = Self::door_llm(&setup, &request.spec, &resolved).map(|(llm, without_llm)| {
            let mut door = DoorRequest::new(network.clone(), String::new(), llm, resolved.limits.time);
            door.without_llm = without_llm;
            door.egress = resolved.egress.as_ref().map(|egress| egress.hosts.clone()).unwrap_or_default();
            door.mcp.clone_from(&resolved.tools);
            // The app's tools at the route of this run, beside the remote servers.
            door.mcp.extend(resolved.app.as_ref().map(|app| app.app_route(R::TYPE, &run_name)));
            door
        });
        if let Some(door) = &mut door_request {
            let (secrets, asked) = (self.secrets.clone(), door.clone());
            let secret: DoorSecret = step
                .run(SECRET, |_key| async move { Ok::<_, HandlerError>(DoorSecret::read(secrets.as_deref(), asked)) })
                .await?;
            if let Some(why) = secret.missing {
                let left = Self::forget(step, &self.outputs, &outputs).await?;
                return Ok(RunEnd { outputs: left, ..RunEnd::not_started(EndReason::Door, why) });
            }
            door.token = secret.token;
        }
        let token = door_request.as_ref().map(|door| door.token.clone());

        if let Some(permits) = &setup.permits {
            let notice = step.take_permit(PERMIT, permits).await?;
            if notice.kind != PermitNoticeKind::Granted {
                let why = format!("the permit pool {} answered {}", permits.pool, kind_name(notice.kind));
                let left = Self::forget(step, &self.outputs, &outputs).await?;
                return Ok(RunEnd { outputs: left, ..RunEnd::not_started(EndReason::Pool, why) });
            }
        }
        let mut node = None;
        if let Some(placement) = &setup.placement {
            let answer = step.take_place(PLACE, placement, setup.needs.clone()).await?;
            match (answer.kind, answer.node) {
                (PlacementAnswerKind::Granted, Some(granted)) => {
                    node = Some(NodeId::new(granted).map_err(HandlerError::permanent)?);
                }
                (kind, _) => {
                    if setup.permits.is_some() {
                        step.release(PERMIT).await?;
                    }
                    let why = format!("the placement pool {} answered {}", placement.pool, kind_name(kind));
                    let left = Self::forget(step, &self.outputs, &outputs).await?;
                    return Ok(RunEnd { outputs: left, ..RunEnd::not_started(EndReason::Pool, why) });
                }
            }
        }

        let deadline = end_deadline(&resolved.limits);
        let runtime = resolved.image.runtime.clone();
        let mut door = None;
        if let Some(door_request) = door_request {
            let initial = ContainerState::new(door_request);
            let door_container = Self::door(&setup);
            let mut target = Target::child(&door_container, &initial);
            if let Some(node) = &node {
                target = target.pinned_to(node.clone());
            }
            door = Some(step.request(DOOR, target, |reply| ContainerMsg::StartWithReply { reply }).await?);
        }
        let container = Self::container(&setup);
        let mut container_request = ContainerRequest::new(request.spec.clone(), resolved);
        container_request.network = Some(network);
        // The token the `secret` step saved, so every replay sends the same; the agent never gets the key.
        container_request.door_token = token;
        // From the saved check, as the policy cannot add files.
        container_request.stored = stored;
        let initial = ContainerState::new(container_request);
        let mut target = Target::child(&container, &initial);
        if let Some(node) = node {
            target = target.pinned_to(node);
        }
        let start = step.request(START, target, |reply| ContainerMsg::StartWithReply { reply }).await?;
        // The door's container's name, also the key of its outputs, which every end from here on names when the run
        // asked for its door: from the saved `setup`, so a replay names the same.
        let door_outputs = format!("{}door-{}", self.prefix, setup.container);
        let named_door = door.is_some().then(|| door_outputs.clone());
        let end: ContainerEnd = match step.wait_timeout(END, &start, deadline).await? {
            Waited::Received(end) => end,
            Waited::TimedOut => {
                Self::stop_door(step, &setup, door.as_ref()).await?;
                let counts =
                    Self::read_door_usage(step, &setup, door.is_some(), &self.outputs, door_outputs.clone()).await?;
                Self::remove(step, &setup, door.is_some()).await?;
                Self::give_back(step, &setup).await?;
                let why = "the container's end did not come within the time limit plus 90 minutes";
                let end = RunEnd {
                    outputs: Some(outputs),
                    door_outputs: named_door,
                    ..RunEnd::failed(EndReason::NoEnd, why)
                };
                return Ok(end.with_door_counts(counts));
            }
        };
        let door_end = Self::stop_door(step, &setup, door.as_ref()).await?;
        let counts = Self::read_door_usage(step, &setup, door.is_some(), &self.outputs, door_outputs).await?;

        let store = Arc::clone(&self.outputs);
        let schema = request.spec.output_schema.clone();
        let run_end: RunEnd = step
            .run(READ, |_key| async move {
                Ok::<_, HandlerError>(read_end(&*store, &outputs, &end, schema.as_ref(), runtime.as_deref()).await)
            })
            .await?;
        Self::remove(step, &setup, door.is_some()).await?;
        Self::give_back(step, &setup).await?;
        Ok(RunEnd { door_outputs: named_door, ..run_end.with_door(door_end.as_ref()).with_door_counts(counts) })
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, _request: RunRequest) -> HandlerResult {
        let start = cleanup.main_request::<ContainerEnd>(START)?;
        let door = cleanup.main_request::<ContainerEnd>(DOOR)?;
        if start.is_some() || door.is_some() {
            let Some(setup) = cleanup.main_result::<Setup>(SETUP)? else {
                return Err(HandlerError::permanent("the main journal has a start or a door and no setup"));
            };
            let (container, door_container) = (Self::container(&setup), Self::door(&setup));
            let mut start_open = None;
            if let Some(start) = &start
                && matches!(cleanup.main_reply(start)?, MainReply::Open)
            {
                let Some(Checked::Resolved { resolved, .. }) = cleanup.main_result::<Checked>(CHECK)? else {
                    return Err(HandlerError::permanent("the main journal has a start and no resolved check"));
                };
                start_open = Some((start, end_deadline(&resolved.limits)));
            }
            let door_open = match &door {
                Some(door) if matches!(cleanup.main_reply(door)?, MainReply::Open) => Some(door),
                _ => None,
            };
            if start_open.is_some() {
                cleanup.send(STOP, &container, ContainerMsg::Stop).await?;
            }
            if door_open.is_some() {
                cleanup.send(DOOR_STOP, &door_container, ContainerMsg::Stop).await?;
            }
            if let Some((start, deadline)) = start_open {
                let _waited = cleanup.wait_timeout(END, start, deadline).await?;
            }
            if let Some(door) = door_open {
                let _waited = cleanup.wait_timeout(DOOR_END, door, DOOR_END_WAIT).await?;
            }
            if start.is_some() {
                cleanup.send(REMOVE, &container, ContainerMsg::Remove).await?;
            }
            if door.is_some() {
                cleanup.send(DOOR_REMOVE, &door_container, ContainerMsg::Remove).await?;
            }
        }
        cleanup.give_back(PLACE).await?;
        cleanup.give_back(PERMIT).await?;
        // A run that never asked for its agent container leaves no record. A failed remove is logged and the cleanup
        // still ends well: a cancelled run has no end to name the key in.
        if start.is_none()
            && let Some(setup) = cleanup.main_result::<Setup>(SETUP)?
        {
            let outputs = format!("{}{}", self.prefix, setup.container);
            let _left = Self::forget(cleanup, &self.outputs, &outputs).await?;
        }
        Ok(())
    }
}
