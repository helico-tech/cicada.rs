# Run agents

An agent run puts one agent program in a container on one task and answers once
([ADR 0097](../adr/0097-an-agent-sandbox.md)). The program is Claude Code or a plain command. Its container has no
network, mounts only what the host's catalog names, and runs under the run's limits. Three parts make a run:

- **The spec and its check** (`cicada-agents`): an author writes a `RunSpec` in plain JSON, and the host's
  `RunPolicy` checks it for that author and resolves its names. `Catalog` is the ready-made policy.
- **The run** (`cicada-agents`): `AgentRun`, a [flow](actors.md#flows) under a type name of the host, runs one agent
  container as its child and answers with a `RunEnd`.
- **The runner** (`cicada-sandbox`): the program inside the container, `cicada-sandbox run`. It runs the agent program,
  writes its events and checks its result. [Build an agent image](#build-an-agent-image) with it.

**Command runs work end to end. Claude Code runs cannot reach a model yet**: the container has no network, and the door
that gives the agent its model comes in a later release (ADR 0097). Until then, use command runs; the `claude-code`
image runs commands too, such as `claude --version`.

Add `cicada-agents` from the same tag as the other crates ([install](../how-to/install.md#choose-the-crates)), with
`cicada-actors` to start runs and `cicada-containers` for the container runtime and the output store:
`features = ["docker"]` for `DockerRuntime`, and `features = ["testing"]` in dev-dependencies for `FakeRuntime`.
`cicada-agents` is the only library crate that depends on `cicada-containers`. Generate the rustdoc with
`cargo doc -p cicada-agents --no-deps`; [`tests/run.rs`](../../crates/cicada-agents/tests/run.rs) tests each behaviour
of the run.

## The run spec and its catalog

An agent run takes one fixed spec. An author writes it as plain camelCase JSON, `RunSpec`:

```json
{"harness": {"kind": "command", "argv": ["sh", "-c", "make test > /out/report.txt"]},
 "image": "node-agent", "prompt": "Run the tests and report",
 "instructions": {"AGENTS.md": "Be brief."}, "skills": {"review": {"SKILL.md": "Review the change."}},
 "inputs": {"task.json": "{\"id\": 7}"}, "mounts": ["mirror"],
 "checkout": {"mount": "mirror", "commit": "4f2a9c1"},
 "limits": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296, "outputBytes": 104857600},
 "outputSchema": {"type": "object", "required": ["summary"]}}
```

- `harness` is `{"kind": "claudeCode", "model"?, "maxTurns"?}` or `{"kind": "command", "argv"}`.
- Only `harness`, `image` and `prompt` are required. A field the spec does not know fails to parse.
- `image` and `mounts` are names in the host's catalog. A spec holds no secret, image reference, host, path or URL.
- `instructions` and `inputs` map a file name to its text (text only for now). `skills` map a skill name to its files.
- `checkout` names a commit of a Git repository on one of the spec's mounts.
- `changes: true` (from 0.36.3, only with a `checkout`) asks for what the agent changed in `/work`, as one patch
  against the checked-out commit ([the changes in the answer](#the-changes-in-the-answer)). The patch may be at most a
  quarter of the run's `outputBytes`.
- `limits` asks for a time, CPU in thousandths of a core, memory and output bytes; a limit left out takes the
  catalog's default.
- `outputSchema` is the JSON Schema (draft 2020-12) that the run's result must match.

The host checks a spec for its author with a `RunPolicy`: `policy.check(&spec, &author).await` gives a `Resolved` (the
image reference, the mounts read-only at their targets, the checkout and every limit set), or a `PolicyError`:
`Refused(Refusal)`, with a fixed `rule` such as `image.unknown` and a `message` that names the item, or `Unavailable`
when a policy of the host's own cannot answer now. The ready-made policy is `Catalog`, from config that a host writes in
Rust or reads from any format serde reads, such as TOML. This catalog refuses a spec that asks for 3 hours:

<!-- doctest
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@25
# let full: RunSpec = serde_json::from_value(serde_json::json!({
#     "harness": {"kind": "command", "argv": ["sh", "-c", "make test > /out/report.txt"]},
#     "image": "node-agent", "prompt": "Run the tests and report",
#     "instructions": {"AGENTS.md": "Be brief."}, "skills": {"review": {"SKILL.md": "Review the change."}},
#     "inputs": {"task.json": "{\"id\": 7}"}, "mounts": ["mirror"],
#     "checkout": {"mount": "mirror", "commit": "4f2a9c1"},
#     "limits": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
#     "outputSchema": {"type": "object", "required": ["summary"]}
# }))?;
# let resolved = catalog.check(&full, &Author::new("ann", ["writers"])).await?;
# assert_eq!(resolved.checkout.map(|c| c.target), Some("/mnt/mirror".to_owned()));
# Ok(())
# }
-->
```rust
use cicada_agents::{Author, Catalog, CatalogConfig, PolicyError, RunPolicy, RunSpec};

let catalog = Catalog::new(toml::from_str::<CatalogConfig>(r#"
    [images.node-agent]
    reference = "registry.example.com/agents/node@sha256:4f2a9c1e"
    [mounts.mirror]
    kind = "volume"
    source = "factory-mirror"
    target = "/mnt/mirror"
    [limits]
    default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
    max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
    [groups.admins.max]
    time = "PT8H"
"#)?)?;

let spec: RunSpec = serde_json::from_value(serde_json::json!({
    "harness": {"kind": "claudeCode"}, "image": "node-agent", "prompt": "Fix the build", "limits": {"time": "PT3H"}
}))?;
let Err(PolicyError::Refused(refusal)) = catalog.check(&spec, &Author::new("ann", ["writers"])).await else {
    panic!("3 hours are over the maximum of an author whose groups set none");
};
assert_eq!(refusal.rule, "limits.time");
assert_eq!(refusal.message, "time PT3H: over the author's maximum, PT2H");
assert!(catalog.check(&spec, &Author::new("bo", ["admins"])).await.is_ok());
```

An author's maximum per limit is the largest of their groups' that set it, else the catalog's. A limit the spec does
not set takes the lower of the default and that maximum. An image entry may also set `pull` (`ifMissing`, the default,
`never` or `always`).

From 0.36.1 an image entry may also set `runtime`: the OCI runtime its runs' containers run under, such as `runsc` for
gVisor, so an agent with a shell does not share the machine's kernel. Only the host's catalog names it; a spec with a
`runtime` field fails to parse. `Catalog::new` refuses a malformed name with a `CatalogError` for `images.<name>`. The
Docker daemon must have the runtime, or the run's container fails to create and the run ends `notStarted`. Register
`runsc` with `--overlay2=none` ([the `runtime` field](containers.md#runtime-calls)). Without it the container's writes
stay inside gVisor, and a run ends `failed` (`noEndFile`) with a message that says the runtime may have kept them. No
run under `runsc` is part of Cicada's tests.

```toml
[images.node-agent]
reference = "registry.example.com/agents/node@sha256:4f2a9c1e"
runtime = "runsc"
```

The rules, in the order they are checked, are listed on `Refusal` in the rustdoc. The spec's own check
(`RunSpec::check`) comes first: `spec.size`, `spec.text`, `spec.depth`, `input.name`, `input.reserved`,
`instruction.name`, `skill.name`, `skill.path`, `harness.argv`, `checkout.commit`, `checkout.mount`, `changes.checkout`
(changes asked without a checkout) and `schema.invalid`. Then the catalog's: `image.unknown`, `mount.unknown`,
`limits.time`, `limits.cpu`, `limits.memory` and `limits.output`. A host can match on `rule`; `message` is for the
author.

- Images and mounts are open to every author. A host that keeps one for a group wraps `Catalog` in its own
  `RunPolicy`.
- A group with a lower maximum lowers it for its members on purpose. Put guests in no other group that sets the limit.
- Limits have floors, as Docker reads 0 as no limit: time and output above 0, `cpuMillis` at least 10 and
  `memoryBytes` at least 6 MiB.
- `Catalog::new` refuses a mount target that is, holds or lies in `/in`, `/out`, `/work`, `/tmp` or another mount's
  target, with a `CatalogError` that names the entry. A mount that a spec names twice is mounted once.

## Running a run

A host names its runs with a type of its own that implements `Runs`. It builds `AgentRuns` from its policy, its
container runtime, the containers' settings (whose prefix starts each container's name) and its output store (where
each run's `/out` is kept), and hosts two actor types: `runs.flow()`, the run, and `runs.containers()`, its agent
containers.

<!-- doctest
# fn host(store: cicada::store::Store, config: cicada_agents::CatalogConfig) -> Result<(), Box<dyn std::error::Error>> {
@@20
# let _ = node;
# Ok(())
# }
-->
```rust,no_run
use std::sync::Arc;

use cicada::runtime::ActorSystem;
use cicada_agents::{AgentRuns, Catalog, Runs};
use cicada_containers::{ContainerSettings, DockerRuntime, FolderOutputStore};

struct FactoryRuns;

impl Runs for FactoryRuns {
    const TYPE: &'static str = "factory.agent-run";
    const CONTAINER_TYPE: &'static str = "factory.agent-container";
}

let runs = AgentRuns::<FactoryRuns>::new(
    Arc::new(Catalog::new(config)?),
    Arc::new(DockerRuntime::connect()?),
    ContainerSettings::new("agent-")?,
    Arc::new(FolderOutputStore::new("/var/lib/factory/outputs")),
);
let node = ActorSystem::builder(store).host(runs.flow()).host(runs.containers());
```

A host with more than one node, or that wants the [transcript](#reading-a-transcript) of a running run stored as it
goes, also runs the archiver of the agent containers' logs as an app task, as for its own container jobs
([archive the logs](containers.md#archive-the-logs)). Call `archiver` before you hand `runs` out, as it takes
`&mut self`:

<!-- doctest
# use std::sync::Arc;
# use cicada_agents::{AgentRuns, RunPolicy, Runs};
# use cicada_containers::{ContainerRuntime, OutputStore};
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# fn app(
#     policy: Arc<dyn RunPolicy>,
#     runtime: Arc<dyn ContainerRuntime>,
#     outputs: Arc<dyn OutputStore>,
# ) -> Result<cicada_app::App, Box<dyn std::error::Error>> {
@@12
# Ok(app)
# }
-->
```rust,no_run
use cicada_app::App;
use cicada_containers::{ArchiveSettings, ContainerSettings};

let mut runs = AgentRuns::<FactoryRuns>::new(policy, runtime, ContainerSettings::new("agent-")?, outputs);
let archiver = runs.archiver(ArchiveSettings::new())?;
let app = App::new()
    .host(runs.flow())
    .host(runs.containers())
    .task("agent-logs", move |_system, stopping| async move {
        archiver.run(async move { stopping.wait().await }).await;
        Ok(())
    });
```

Without an archiver the container actor still stores the whole log at the container's end, so a late viewer loses
nothing; only viewers on other nodes, or past the follow cap, see nothing until the end. Run one archiver per Docker
daemon, as for any job. From 0.36.3 both store the logs without the stdout lines that are `delta` events.

A run is a flow run whose input is `RunRequest::new(spec, author)`. Start it with
`FlowRun::<AgentRun<FactoryRuns>>::named(key).start(api, request)`, as in [Test a run](#test-a-run), or from another
flow with [`Step::request_flow`](actors.md#waiting-for-another-run). A run does this, in order:

1. It saves the host's pools and a random container id.
2. It checks the spec: its own check, then the policy. It saves the answer, so a replay never asks again.
3. With pools, it takes a permit and a place ([pools and cancel](#pools-and-cancel)).
4. It creates the container as its child, pinned to the place's node when it has one.
5. It waits for the container's end, at most the time limit plus 90 minutes (`END_ROOM`).
6. It reads `/out/end.json` and, with an output schema, `/out/result.json` from the output store.
7. It removes the container, gives back the place and the permit, and answers with a [`RunEnd`](#how-a-run-ends).

A run never retries. The caller retries a run, as the [job graph](actors.md#job-graph) can.

**The container.** It runs the image the policy resolved, under the image's `runtime` when it names one, with no network
at all, each mount read-only, the CPU and memory limits, the time limit as its timeout, all capabilities dropped,
`no_new_privileges`, at most 512 processes (`PIDS_LIMIT`) and no init process, as the runner is process 1. Its root file
system stays writable, as `/in`, `/out`, `/work` and `/tmp` are on it. The image's entry point is `cicada-sandbox run`.
Before the container starts, the run writes `/in/run.json` (the runner's `RunFile`), the instructions to
`/in/instructions/`, the skills to `/in/skills/<skill>/` and the inputs to `/in/<name>`. At its end the container actor
copies `/out` into the output store ([outputs at the end](containers.md#outputs-at-the-end)), at most 1000 entries and
the limits' `outputBytes`.

- The container's name is the prefix and the random id the run saved, never the run's key. So a key used again after a
  delete reads nothing of the old run.
- A run stays until it is deleted: `AgentRun` has no [`Flow::keep`](actors.md#removing-ended-runs). Its `/out` stays
  in the output store until the host deletes it by the `outputs` key of the `RunEnd`, or the containers' settings have
  an [`output_retention`](containers.md#retention).
- Without pools the container is not pinned. Use one node, or nodes that reach one Docker, as for any container job
  ([containers and Docker placement](../operations.md#containers-and-docker-placement)).
- The policy is asked once, in the run's first steps. A host can also call it when an author saves an automation, so
  the author sees a refusal at once.

### Versions

Both types' version is the host's `Runs::VERSION` (1 by default) plus `AGENTS_VERSION`, Cicada's part. `AGENTS_VERSION`
is 2 since 0.36.3, which added the spec's `changes` and `RunEnd::changes` (1 since 0.36.1, which added the image's
`runtime` to the resolved run, and 0 in 0.36.0). Images must be rebuilt from 0.36.3 for runs that ask for changes
([upgrade to 0.36.3](../how-to/upgrading.md#upgrade-to-0363)). Cicada raises `AGENTS_VERSION`
when the spec, `RunEnd` or the container's request change, as it raises `FLOW_VERSION` for flows. A host raises its
`VERSION` only for reasons of its own ([the contract of a type](core.md#the-contract-of-a-type)). The flow's base
version is `FLOW_VERSION`, and the container's `CONTAINER_VERSION`, as for every flow and container job.

## How a run ends

A run answers once with `RunEnd`: flat JSON with the fields its `outcome` needs.

| `outcome` | When | Fields |
| --- | --- | --- |
| `completed` | The runner's `end.json` says `completed`, the container exited 0, and the result passed the node's check | `result`, with an output schema |
| `refused` | The spec's own check or the policy refused it | `refusal` (`rule`, `message`) |
| `notStarted` | The policy could not answer (`policyUnavailable`), a pool gave no permit or place (`pool`), or the container was not made (`container`) | `reason`, `message`; for `container` also `code` when there is one, `kind` and `logTail` |
| `timedOut` | The container ran past the time limit | |
| `invalidOutput` | The runner's or the node's check of `/out/result.json` failed | `message` |
| `failed` | See `reason` below | `reason`, `message`, `code`, `kind`, `logTail` |
| `stopped` | The container, or the runner, was stopped | |

The `reason` of a `failed` run is one of these:

- `noEnd`: the container's end did not come within the time limit plus 90 minutes, as when its pinned node died. The
  run sends it `Remove` and gives the pools back.
- `noEndFile`: `/out/end.json` is missing, over 64 KiB or not a runner's end.
- `endMismatch`: `end.json` names an outcome whose exit code is not the container's. The agent wrote it, and the runner
  failed before it could.
- `outputs`: the output store failed three reads, a second apart. The files stay for the caller.
- `badInput`, `programFailed` or `runnerFailed`: the runner's own outcome
  ([outcomes and exit codes](#outcomes-and-exit-codes)).
- `container`: the runtime ended the container; its `kind` says how.

Every run whose container started also has `outputs` (the output store's key of its `/out`) and, from `end.json`,
`usage` (tokens, and the cost when the program reports one), `session` (the agent program's session id; its file is
`/out/session/<session>.jsonl`), `model` and `lastSeq`.

**The node checks the result again**, as the agent can write `/out` itself: at most 64 KiB (`MAX_RESULT_BYTES`), no
NUL in a string or key, at most 32 levels deep, and valid against the schema. The run reads `end.json` and
`result.json` only when the output store's listing shows them at most 64 KiB, so an agent cannot make the node read a
large file: a larger `end.json` is `failed` with `noEndFile`, a larger `result.json` `invalidOutput`. A text taken
from `end.json` loses its NUL characters and is cut at 1 KiB.

- `RunOutcome` and `EndReason` are `non_exhaustive`: give a `match` on them a `_` arm. A later release adds an outcome
  for a run over its budget.
- A large `/out` can lose `end.json`: the copy keeps Docker's archive order and stops at its limits. The run then
  answers `noEndFile`. For a run that asks for changes the copy keeps 1,002 entries and `outputBytes` plus the patch's
  `maxBytes` plus 64 KiB, so the patch and `end.json` fit whenever the agent's own files keep within `outputBytes` and
  1,000 entries.

### The changes in the answer

From 0.36.3 a run whose spec asks for `changes` has `changes` in its `RunEnd`, a `RunChanges`
([ADR 0105](../adr/0105-changes-come-back-as-one-patch.md)):

- `base`: the full id of the checked-out commit.
- `patch`, a `PatchState`: `written` (the output store holds `/out/changes/changes.patch` under the run's `outputs`),
  `none` (nothing changed, or the step failed), `tooLarge` (over a quarter of `outputBytes`, not kept) or `lost` (the
  runner wrote it, but the store does not hold it).
- `error`: when the runner's step failed, git's message cut at 1 KiB.

The node takes `changes` only from an end it trusts: the container exited, `end.json` matched its exit code, and the
run ended `completed`, `invalidOutput`, or `failed` with `programFailed`. A stopped, timed-out or otherwise failed run
has none. Apply the patch with `git apply` on a checkout of `base`; it is a binary patch, which `git apply` handles. The
host decides whether and where to apply it, as the agent has no credential that writes.

- `PatchState` is `non_exhaustive`: give a `match` a `_` arm.
- The agent's commits and their messages are not given back: the patch is the folder as it is, committed or not. An
  agent that should explain its change says so in its result.
- An image built before 0.36.3 refuses the `changes` field of `run.json`: only a run that asks for changes fails there,
  as `failed` with `badInput`. Rebuild the image from 0.36.3 before asking.
- [The changes step](#the-changes-step) says what the patch holds.

## Pools and cancel

`AgentRuns::with_permits(Permits::named("agents"))` and `with_placement(Placement::named("dockers"), ["docker"])` make
each run hold a permit and a place while its container lives, and pin the container to the granted node
([ADR 0091](../adr/0091-a-flow-as-the-caller-of-the-pools.md); [permit pool](actors.md#permit-pool),
[placement pool](actors.md#placement-pool)). A run that gets no permit or place answers `notStarted` with the reason
`pool`. A run saves the pools at its start, so a host that restarts with other pools changes no run under way.

A cancel is a flow's [cancel](actors.md#cancelling-a-run): the run ends cancelled, not with a `RunEnd`. Its cleanup
sends the container `Stop` when the container was started and its end had not come, and waits for that end, so the
pools stay held while the container runs. Then it sends `Remove` and gives back the place and the permit.

The cleanup's wait starts afresh at the cancel, with its own time limit plus 90 minutes. So a container that never ends
after a late cancel holds the pools up to about twice that time from the run's start.

## Reading a transcript

From 0.36.3 `runs.transcript(&system, key, from_seq)` gives a run's events from `from_seq` on
([ADR 0103](../adr/0103-transcripts-are-the-archived-container-log.md)): each `seq` once and in order, each a
`TranscriptLine { seq, line }` with the line exactly as the agent container wrote it, so a newer image's fields
survive. It is `None` for an absent run. This loop is from `a_viewer_on_the_runs_node_follows_the_container` in
[`tests/transcript.rs`](../../crates/cicada-agents/tests/transcript.rs):

<!-- doctest
# use cicada::ActorSystem;
# use cicada_agents::{AgentRuns, Runs};
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# async fn view(runs: &AgentRuns<FactoryRuns>, system: ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
@@7
# Ok(())
# }
-->
```rust,no_run
use futures::StreamExt;

let Some(mut transcript) = runs.transcript(&system, "r1", 1).await? else { return Ok(()) }; // an absent run
while let Some(item) = transcript.next().await {
    let line = item?; // a TranscriptError is the stream's last item
    println!("{} {}", line.seq, line.line);
}
```

Where the events come from:

- **After the end** (the run is `done`, `cancelled` or `failed`): `/out/transcript.jsonl` from the output store, every
  stored event whole. When that file is missing (the copy skipped it, the run ended `noEnd` or `notStarted`, or
  `output_retention` removed the outputs), the stored log. Then the stream ends.
- **On the run's node** (its container pinned to this node, or not pinned at all, as without placement): the stored
  lines up to the store's cursor, then a follow of the container from that cursor. An event comes well under a second
  after the agent writes it, and `delta` events come too.
- **On another node**: the stored lines, then the store again every interval (the [archiver's](#running-a-run), 2 s by
  default). An event comes within about two intervals: the archiver's, then the reader's.
- **Before the container exists** (the check, the permit, the place): the reader looks again every interval. A run that
  ended without a container (refused, not started) gives an empty stream.

A viewer that connects again passes the last `seq` it got plus one.

- `delta` events are never stored: only a live viewer on the run's node sees them. A log stored by 0.36.2 or earlier
  can hold them, and stderr lines; the reader never gives those from the store.
- A line on stdout may be cut (`cut: true`, the runner's 15 KiB line cap). A live viewer gets it cut; only a reader that
  starts after the end gets the whole event from `/out/transcript.jsonl`, which it reads whole into memory.
- At most 32 follows at once per `AgentRuns` (`MAX_FOLLOWS`): a viewer past them reads as on another node. Each follow
  holds a Docker log stream while it watches. A runtime that cannot follow a log (`Unsupported`, such as Docker's log
  driver `none`) also reads as on another node.
- An `Unavailable` of the output store, a `DaemonUnavailable` of the runtime, an unavailable actors' store or a broken
  follow is tried again after 1 s, doubling to 30 s. The sixth in a row, and any other error at once, is the stream's
  last item; the viewer then reads again from its last `seq`. Six in a row counts until a read of the output store or a
  followed line succeeds, so separate hiccups on a quiet run add up. The call itself fails only when the first read of
  the run fails or the key is not valid.
- A run that timed out may show `done` before the last of its log is stored. A viewer then gets the stored log without
  its tail, and reads it whole when it connects again.
- Do not read the stream inside an actor turn: it waits as long as the run works.

## A transcript over HTTP

`runs.transcript_router(&system)` gives an axum router with one route, `GET /agent-runs/{type}/{key}/transcript`,
which serves the transcript to a browser as Server-Sent Events. The host merges it with `App::http`, or into its own
axum app. The type's name is a literal segment, so the routers of two run types merge without a clash. Call `archiver`
first: the router copies the readers' interval when it is built. From the rustdoc example of
`AgentRuns::transcript_router`:

<!-- doctest
# use std::sync::Arc;
# use cicada_agents::{AgentRuns, RunPolicy, Runs};
# use cicada_containers::{ContainerRuntime, OutputStore};
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# fn is_session(_cookie: &axum::http::HeaderValue) -> bool { true }
# fn app(
#     policy: Arc<dyn RunPolicy>,
#     runtime: Arc<dyn ContainerRuntime>,
#     outputs: Arc<dyn OutputStore>,
# ) -> Result<cicada_app::App, Box<dyn std::error::Error>> {
@@28
# Ok(app)
# }
-->
```rust,no_run
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use cicada_app::App;
use cicada_containers::{ArchiveSettings, ContainerSettings};

/// The host's own check of a browser's session cookie.
async fn signed_in(request: Request, next: Next) -> Result<Response, StatusCode> {
    match request.headers().get(header::COOKIE) {
        Some(cookie) if is_session(cookie) => Ok(next.run(request).await),
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}

let mut runs = AgentRuns::<FactoryRuns>::new(policy, runtime, ContainerSettings::new("agent-")?, outputs);
let archiver = runs.archiver(ArchiveSettings::new())?; // first: the router copies its interval
let app = App::new()
    .host(runs.flow())
    .host(runs.containers())
    .task("agent-logs", move |_system, stopping| async move {
        archiver.run(async move { stopping.wait().await }).await;
        Ok(())
    })
    .http(move |router, system| {
        let transcripts = runs.transcript_router(system).route_layer(middleware::from_fn(signed_in));
        router.merge(transcripts)
    });
```

**Auth is the host's.** The router checks nothing, and `App::tokens` does not cover routes a host merges
([ADR 0087](../adr/0087-scoped-bearer-tokens-for-serve.md)). A transcript holds the agent's work and its tools'
answers, so merge the router only under an auth layer of the host's own that a browser can pass. A browser's
`EventSource` sends no `Authorization` header: the layer takes a cookie, or the page reads the stream with `fetch` and
sends its own header. Listening on loopback is no protection, as DNS rebinding reaches it
([ADR 0090](../adr/0090-serve-requires-auth.md)): a host that merges a dashboard on loopback without auth adds auth
before it merges this router. A route of the host's own that calls `transcript` needs the same auth.

**The wire.**

- Each event: `id: <seq>`, `event: event`, and as `data` the event's JSON line as the agent container wrote it, in
  `seq` order.
- The start: `?from=<seq>`, 1 without it. A `Last-Event-ID` header, which `EventSource` sends when it connects again,
  wins: the stream starts after it.
- At the transcript's end: `event: end` with `data: {}`, and the response ends. A page closes its `EventSource` on it.
- The reader's error: `event: failed` with `{"message": "…"}` (not `error`, which `EventSource` fires itself), and the
  response ends; `EventSource` connects again from its last `id`. A failed lookup of the run in the actors' store, such
  as an unavailable store, is a `200` with that one event, so `EventSource` connects again rather than give up on a
  `5xx`.
- Before the stream: a key that does not decode (`%FF`), a key the run type refuses (`.`) and an absent run are `404`
  with the problem type `urn:cicada:problem:not-found`; a `from` or `Last-Event-ID` that is not a whole number is `400`
  `urn:cicada:problem:bad-request`. Both bodies are the core's `Problem` as `application/problem+json`. The key is
  percent-encoded once, as on `/actors/{type}/{key}`: the run `team/r1` is
  `/agent-runs/factory.agent-run/team%2Fr1/transcript`.
- A `: keep-alive` comment each 15 seconds without output; `Cache-Control: no-cache` and `X-Accel-Buffering: no`, as
  on `GET /changes` ([streams and proxies](../operations.md#streams-and-proxies)).

A page in a browser:

```js
const source = new EventSource(`/agent-runs/factory.agent-run/${encodeURIComponent(key)}/transcript`);
source.addEventListener("event", (e) => show(JSON.parse(e.data)));   // e.lastEventId is the seq
source.addEventListener("end", () => source.close());
source.addEventListener("failed", (e) => note(JSON.parse(e.data).message));   // EventSource connects again
```

- A page that ignores `end` connects again every few seconds (a browser's own delay) and reads the whole transcript
  file each time.
- Event text comes from the agent (tool answers, web pages): show it as plain text, never as HTML.
- The router shares the cap of 32 follows with `transcript` on the same `AgentRuns`: a viewer past it reads the store,
  more slowly, and the route says nothing of it. A response that ends drops its reader and frees its follow; a client
  that goes away frees it at the next write that fails, within about 15 seconds.
- The live path is fast only when the node that serves the browser runs the run's container. With placement on worker
  nodes, a viewer reads the store and waits about two intervals for an event.
- The route is the host's, so it is not in `docs/openapi.json`.

## Build an agent image

A run's image needs `cicada-sandbox run` as its entry point, a user that is not root with a home folder (Git and
Claude Code write under `$HOME`), and `/work` and `/out` owned by that user. `images/agent/Dockerfile` has two ready
images and the binary alone. Build them from the repository root:

```sh
docker build --target command -f images/agent/Dockerfile -t agent-command .       # Debian, git
docker build --target claude-code -f images/agent/Dockerfile -t agent-claude .    # Node, git, Claude Code 2.1.346
docker build --target sandbox -f images/agent/Dockerfile -t cicada-sandbox .      # the binary alone, FROM scratch
```

To make your own image, build the `sandbox` target from a release tag, without a checkout:

```sh
docker build --target sandbox -t cicada-sandbox:0.36.3 -f images/agent/Dockerfile \
  https://github.com/helico-tech/cicada.rs.git#v0.36.3
```

Then copy the binary in, with the user, folders and entry point of the `command` target:

```dockerfile
FROM debian:bookworm-slim
COPY --from=cicada-sandbox:0.36.3 /usr/local/bin/cicada-sandbox /usr/local/bin/
# git: the runner checks the run's commit out with it, and builds the run's changes, ignoring the image's git config.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --user-group --create-home --home-dir /home/agent agent \
 && mkdir -p /work /out && chown agent:agent /work /out
USER agent
WORKDIR /work
ENTRYPOINT ["/usr/local/bin/cicada-sandbox", "run"]
```

Name the image's tag in the catalog, with `pull = "never"` for an image that exists only on the Docker host
([local images](containers.md#local-images)):

```toml
[images.node-agent]
reference = "agent-command"
pull = "never"
```

- No image is published. The repository is private, so the build from the tag's URL needs Docker to have Git access
  to it; otherwise build from a checkout of the tag.
- The binary is static (musl), so it runs in any Linux image of its machine type. Build it on the machine type of your
  Docker hosts; amd64 and arm64 build natively.
- The Claude Code version is pinned on purpose: the harness is tested on that version's output.
- The image's user must be able to write `/out` and make `/work`. With the ready-made `Catalog` these folders come from
  the image, as no mount may be, hold or lie in them. In an image whose `/out` the user cannot write, the runner leaves
  no `end.json`, and the run ends `failed` with the reason `noEndFile`. A `/work` the runner cannot make, or a checkout
  that fails, ends the run `failed` with the reason `badInput`.

## Inside the container

`cicada-sandbox run` is the container's contract with the run. It reads `/in/run.json`, prepares `/work`, runs the
agent program, writes its events, and writes `/out/end.json` last, with an exit code per outcome. Nothing the agent
started runs after it: as process 1 of the container, the runner kills every other process before it checks the
result.

### The folders

- `/in`, which the runner only reads: `run.json` (`{"format": 1, "harness": …, "prompt": …}`, with an optional
  `"checkout": {"from", "commit"}`, `"outputSchema"` and, from 0.36.3, `"changes": {"maxBytes": N}`, only with a
  checkout), `instructions/*.md` (joined in name order) and `skills/<name>/`. Another `format` or an unknown field is
  refused, and so is `changes` without a checkout: the runner ends `badInput`.
- `/work`: the checkout of `commit` from the read-only mount `from`, detached; empty without a checkout. The program
  runs here. From 0.36.3 the runner checks the commit out with git in a cleared environment: no system or user git
  config of the image applies, so no filter, Git LFS smudge or `core.autocrlf` changes a file in `/work`. A file stored
  through LFS stays its pointer, as the node's mirror holds no LFS objects. The commit is resolved to its full id
  before the program starts.
- `/out`: `transcript.jsonl` (every event but `delta`, whole), `session/<session>.jsonl` (Claude Code's own session
  file, to continue the run later), `result.json` (written by the agent), `artifacts/` (the agent's
  [artifacts](#the-built-in-tools)), `changes/changes.patch` ([the changes step](#the-changes-step)) and `end.json`.
  The runner writes `end.json` last, over anything the agent wrote: `outcome`, `exitCode` (the program's), `reason`,
  `session`, `model`, `usage`, `lastSeq`, `message` and, for a run that asks, `changes`
  (`{"base", "patch": "written" | "none" | "tooLarge", "error"?}`).

Each event is also one JSON line on stdout, at most 15 KiB (`runner::LINE_CAP`), as Docker splits a longer log line. A
longer event is cut, marked `"cut": true` and kept whole, with the same `seq`, in the transcript. These lines are the
container's log, so [following its log](containers.md#stream-a-log) shows the run live. Read events as `AgentEvent`
of `cicada-sandbox`: a kind it does not know stays `EventBody::Unknown`. Do not build on Claude Code's own
`stream-json` lines; the runner maps what it knows.

### Outcomes and exit codes

| Exit code | Outcome | When |
| --- | --- | --- |
| 0 | `completed` | The program exited 0 and, with a schema, wrote a result that matches it |
| 2 | `badInput` | Before the program starts: the run's file, its folders, its schema or its checkout are not usable |
| 3 | `programFailed` | The program could not start, exited with another code, was ended by a signal, or ended with a Claude Code reason other than `success`, such as `error_max_turns` |
| 4 | `invalidOutput` | With a schema: `result.json` is missing, not JSON or does not match it (draft 2020-12, nothing loaded from outside) |
| 5 | `stopped` | The runner got SIGTERM |
| 6 | `runnerFailed` | The runner's own I/O failed, it panicked, or its command line was wrong; the cause is on stderr |

When several apply, the first in this order wins: stopped, bad input, program failed, invalid output.

### The changes step

When `run.json` asks for changes and the program ended by itself, the runner builds one binary patch of `/work`
against the checked-out commit ([ADR 0105](../adr/0105-changes-come-back-as-one-patch.md)):

- Untracked files are in it; files that `.gitignore` leaves out are not, but a tracked file that `.gitignore` matches
  stays.
- It is built in a fresh bare clone of the read-only mirror, with `/work` as its work tree and an index of its own. So
  it runs nothing the agent's repository configures (no hook, filter, diff driver or fsmonitor) and uses none of its
  index. Each git it runs has an empty `HOME`, the runner's `PATH`, no global or system config and no hooks.
- A folder below `/work` with its own `.git` that is not ignored is in the patch as a gitlink (git's rule), not as its
  files; one whose repository has no commit fails the step with an `error`.
- The step has 60 seconds, out of the run's time limit; past them its git is killed and the step records an `error`.
  Each git runs in a process group of its own, killed when it ends. As process 1 the runner kills every other process
  again after the step, before it copies the session and checks the result.
- The runner clears `/out/changes/` first, without following a link, so nothing the agent left there looks like its
  output, then writes `changes.patch`, which `git apply` applies to the commit. There is none when nothing changed,
  when the patch is over `maxBytes` (`tooLarge`) or when the step failed. A run that does not ask leaves `/out` as the
  agent wrote it.
- The step's failure ends the run as its program did, with the `error` in `end.json`'s `changes`.

The step hashes every file of `/work` again, so a file stored with CRLF in the commit under an explicit `text eol=lf`
attribute shows in the patch though the agent never touched it (git's own rule: `git status` shows it modified right
after a clone).

### Claude Code in the run

Claude Code runs with a config folder of the run's own (`CLAUDE_CONFIG_DIR`), so nothing in the image's home counts.
It reads no settings, skills or agents from the repository's `.claude/` (`--setting-sources user`). Its `CLAUDE.md` is
the run's instructions, then the checkout's own `CLAUDE.md` when there is one. Permission prompts are off
(`bypassPermissions`): the container is the boundary. Claude Code allows that only for a user that is not root.

### The built-in tools

Claude Code in the run has three tools from the MCP server `cicada` (`cicada-sandbox mcp`, which the runner registers;
no other MCP server of the image counts). In its stream they are `mcp__cicada__<tool>`. They touch only the run's own
files, and nothing reaches out. A command run does not get them.

- `submit_result {result}`: the agent's answer. Its tool schema holds the run's `outputSchema` under `result`, so a
  `$ref` such as `#/$defs/Step` of a schema made by schemars or Pydantic keeps its target. The answer is checked
  against the schema at once. One that does not match is a tool error naming its first 20 problems, and nothing is
  written, so the agent fixes it in the same run and calls again. A valid one is written to `/out/result.json`; the
  last valid call wins. With an output schema, the run's `CLAUDE.md` ends with a line that tells the agent to answer
  through `submit_result`.
- `report_progress {message}`: 1 to 2,000 characters; answers `ok`. The runner emits it as a `progress` event right
  after the call's result, when that result is not an error.
- `add_artifact {path, name?}`: copies a regular file at or below `/work` to `/out/artifacts/<name>`, with symlinks
  resolved, so a link cannot point out of `/work`; `name` defaults to the file's name. A name is 1 to 100 characters
  of `A-Z a-z 0-9 . _ -`, a file at most 10 MiB, and `/out/artifacts` holds at most 100 files. A name used again
  replaces its file.

From 0.36.3 each of the 20 problems a refused `submit_result` names is cut at 1 KiB, as it quotes the wrong value. The
tool's input schema drops the output schema's root `$id` (and `$schema`), and a nested `$id` or a `$dynamicRef` is not
rewritten, so a schema that resolves references through a nested `$id` or a `$dynamicRef` may not resolve in the tool
schema. The runner's own check at the end uses the schema as it is.

The runner still checks the result at the end, as the agent can also write `/out/result.json` itself. The artifact
rules keep a well-meaning agent tidy; they are no security boundary. The run's output limit is.

### Stopping a run

The container actor stops a container with SIGTERM and, 10 seconds later, SIGKILL
([ADR 0066](../adr/0066-container-outputs-at-the-end.md)). The runner, as process 1, then sends every other process
SIGTERM and 3 seconds later SIGKILL, keeps the session and writes `stopped`.

- A stop before or during [the changes step](#the-changes-step) gives back no changes: its git is killed,
  `/out/changes/` is removed and `end.json` has no `changes`.
- The runner must be process 1 of the container: the image's entry point, without `--init`. Otherwise only the
  program's process group is killed, and a process that starts a session of its own (`setsid`) survives.
- A harness kills its program's whole process group as soon as the program exits, also when the run fails or is
  dropped (on Unix; on Windows only the program). As process 1, the runner kills every other process only once the
  program's stdout and stderr are closed: a process that left the group and holds them keeps the run open until it
  closes them or the run's time limit stops it.
- The checkout's `CLAUDE.md` is imported by its path, so the work folder's path must have no spaces (`/work` has
  none).

## Test a run

Run a host's agent runs on `FakeRuntime` and `MemoryOutputStore` with [`TestActors`](core.md#testing-with-testactors)
on virtual time. The fake plays the container: put the runner's files in its `/out`, end it, and read the run's
`RunEnd`:

<!-- doctest
# use cicada_agents::{CatalogConfig, Runs};
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let config: CatalogConfig = serde_json::from_value(serde_json::json!({
#     "images": {"node-agent": {"reference": "registry.example.com/agents/node:1"}},
#     "limits": {
#         "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
#         "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}
#     }
# }))?;
@@43
# Ok(())
# }
-->
```rust
use std::sync::Arc;
use std::time::Duration;

use cicada_actors::{FlowRun, FlowState, FlowStatus};
use cicada_agents::{AgentRun, AgentRuns, Author, Catalog, RunEnd, RunOutcome, RunRequest, RunSpec};
use cicada_containers::{Call, ContainerSettings, ContainerStatus, CopyFile, FakeRuntime, MemoryOutputStore};
use cicada_test::TestActors;
use serde_json::json;

let fake = FakeRuntime::new();
let runs = AgentRuns::<FactoryRuns>::new(
    Arc::new(Catalog::new(config)?),
    Arc::new(fake.clone()),
    ContainerSettings::new("agent-")?,
    Arc::new(MemoryOutputStore::new()),
);
let (flow, containers) = (runs.flow(), runs.containers());
let test = TestActors::builder().with(move |node| node.host(flow).host(containers)).build().await?;

let spec: RunSpec = serde_json::from_value(json!({
    "harness": {"kind": "command", "argv": ["sh", "-c", "make test"]}, "image": "node-agent",
    "prompt": "Run the tests", "outputSchema": {"type": "object", "required": ["summary"]}
}))?;
let run = FlowRun::<AgentRun<FactoryRuns>>::named("r1");
run.start(test.system(), RunRequest::new(spec, Author::new("ann", ["writers"]))).await?;
test.run_until_idle().await;

// The container the run created: its name is the output store's key of its /out.
let created = fake.calls().into_iter().find_map(|call| match call {
    Call::Create(spec) => Some(spec.name),
    _ => None,
});
let name = created.expect("the run created its container");
fake.put_file(&name, CopyFile::new("/out/end.json", r#"{"outcome": "completed", "exitCode": 0}"#));
fake.put_file(&name, CopyFile::new("/out/result.json", r#"{"summary": "all green"}"#));
fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
test.advance_time_by(Duration::from_secs(30)).await;

let state: FlowState<RunRequest, RunEnd> = test.state(&run).await;
assert_eq!(state.status, FlowStatus::Done);
let end = state.output.expect("a done run keeps its RunEnd");
assert_eq!((end.outcome, end.result), (RunOutcome::Completed, Some(json!({"summary": "all green"}))));
assert_eq!(end.outputs, Some(name));
```

[`tests/run.rs`](../../crates/cicada-agents/tests/run.rs) has a test for each outcome, the pools and the cancel, and
the [contract snapshots](core.md#contract-snapshots) of a test host's two types. The E2E class `AgentRunDockerTest`
runs command runs and `claude --version` on real Docker in the images above ([E2E tests](../../e2e/README.md)).
