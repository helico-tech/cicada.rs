# Docs handoff for agent-run

Version: 0.36.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-agents` runs an agent run (ADR 0097, parts 3 and 4): a flow under the host's type name that checks the spec
again, takes a permit and a place when the host gives pools, runs one agent container as its child on no network, and
answers once with a `RunEnd`. Command runs work from this change on; Claude Code runs need the LLM door
(`sandbox-door-llm`), and a real image comes with `agent-image`. Nothing breaks.

New public items: the trait `Runs` (`TYPE`, `CONTAINER_TYPE`, `VERSION` = 1); `AGENTS_VERSION` (0) and `END_ROOM`
(90 minutes); `AgentRuns` (`new(policy, runtime, settings, outputs)`, `with_permits`, `with_placement`, `flow`,
`containers`); the flow `AgentRun<R>` with input `RunRequest` (`spec`, `author`) and output `RunEnd`; the container job
`AgentContainer<R>` with its request `ContainerRequest` (`spec`, `resolved`), `PIDS_LIMIT` (512) and
`CONTAINER_MAX_TURN` (35 minutes); `RunEnd`, `RunOutcome`, `EndReason`, `Usage`, `MAX_END_BYTES` and
`MAX_RESULT_BYTES` (both 64 KiB). The spec's
and the policy's types (`RunSpec`, `HarnessSpec`, `Checkout`, `PartialLimits`, `Author`, `Refusal`, `Resolved`,
`ResolvedImage`, `ResolvedMount`, `ResolvedCheckout`, `Limits`, `Pull`, `MountKind`) now derive `JsonSchema`, as they
are part of the two contracts. `cicada-agents` now depends on `cicada-actors`, `cicada-containers` and `cicada-sandbox`
(with `default-features = false`); it is the only library crate that depends on `cicada-containers`, and
`scripts/ci/dependency-trees.sh` exempts it alone. The crate doc of `cicada-containers` says so.

Proven by `crates/cicada-agents/tests/run.rs` (one test per scenario of `specs/agent-run`), the unit tests of
`crates/cicada-agents/src/end.rs` (how a run ended), the doc examples of `Runs` and `AgentRuns` in `src/run.rs`, and
the contract snapshots `crates/cicada-agents/tests/contracts/test.agent-run.json` and `test.agent-container.json`. No
guarantee row changes. No doc block of a guide breaks.

## 1. The agents guide: running a run

**Where.** The agents guide that agent-spec's handoff starts (proposed `docs/guide/agents.md`), a section after
`The run spec and its catalog`, such as `Running a run`.
**Text.** A host names its runs with a type of its own that implements `Runs`, and builds `AgentRuns` from its policy,
its container runtime, the containers' settings (whose prefix starts each container's name) and its output store
(where each run's `/out` is kept). It hosts two actor types: `runs.flow()`, the run, and `runs.containers()`, its
agent containers. The Rust block is the doc example of `AgentRuns` in `crates/cicada-agents/src/run.rs`:

```rust
struct FactoryRuns;

impl Runs for FactoryRuns {
    const TYPE: &'static str = "factory.agent-run";
    const CONTAINER_TYPE: &'static str = "factory.agent-container";
}

let runs = AgentRuns::<FactoryRuns>::new(policy, runtime, ContainerSettings::new("agent-")?, outputs);
let node = ActorSystem::builder(store).host(runs.flow()).host(runs.containers());
```

A run is a flow run: start it with `FlowRun::<AgentRun<FactoryRuns>>::named(key).start(api, RunRequest::new(spec,
author))`, or from another flow with `Step::request_flow`. What a run does, in order: it saves the host's pools and a
random container id; checks the spec (its own check, then the policy, the answer saved, so a replay never asks again);
takes a permit and a place when the host gives pools; creates the container as its child, pinned to the place's node;
waits for its end at most the time limit plus 90 minutes; reads `/out/end.json` and `/out/result.json` from the output
store; removes the container; gives the place and the permit back; and answers. It never retries: the caller retries a
run (the job graph can).

The container: the image the policy resolved, no network at all, each mount read-only, the CPU and memory limits, the
time limit as its timeout, all capabilities dropped, `no_new_privileges`, at most 512 processes, and no init, as the
runner is process 1. The image's entrypoint is `cicada-sandbox run` (`agent-image` documents it). The run writes
`/in/run.json` (the runner's `RunFile`), the instructions to `/in/instructions/`, the skills to `/in/skills/<skill>/`
and the inputs to `/in/<name>`; the container actor copies `/out` into the output store at the end, at most 1000
entries and the limits' `outputBytes`.

A test of a command run, from `a_completed_command_run_answers_its_result_and_removes_its_container` in
`crates/cicada-agents/tests/run.rs` (shortened; the fake runtime plays the container):

```rust
start(&test, "r1", spec(json!({}))).await;               // a command spec with an output schema
let name = name(&test, "r1").await;                       // "agent-" and the run's container id
let result = ("/out/result.json", json!({"summary": "all green"}));
finish(&test, &fake, &name, 0, &[end_file("completed", 0), result]).await;
let end = output(&test, "r1").await;
assert_eq!(end.outcome, RunOutcome::Completed);
assert_eq!(end.result, Some(json!({"summary": "all green"})));
assert_eq!(end.outputs.as_deref(), Some(name.as_str()));  // the output store's key of /out
```

**Caveats.** The container is keyed by a random id the run saves, never by the run's key, so a key used again after a
delete reads nothing of the old run. A run stays until it is deleted (`AgentRun` has no `Flow::keep`), and its `/out`
stays in the output store until the host deletes it by the `outputs` key, or the containers' settings have an
`output_retention`. Without pools the container is not pinned: use one node, or nodes
that reach one Docker, as for any container job. The policy is asked once, in the run's first steps; a host also calls
it when it saves an automation, so an author sees a refusal at once.

## 2. The agents guide: `RunEnd`

**Where.** The same guide, a section `How a run ends`.
**Text.** A run answers once with `RunEnd`, flat JSON with the fields its outcome needs:

| `outcome` | When | Fields |
| --- | --- | --- |
| `completed` | the runner's `end.json` says `completed`, exit 0, and the result passed the node's check | `result` (with an output schema) |
| `refused` | the spec's own check or the policy refused it | `refusal` (`rule`, `message`) |
| `notStarted` | the policy could not answer (`policyUnavailable`), a pool gave no permit or place (`pool`), or the container was not made (`container`) | `reason`, `message`; for `container` also `code`, `kind` and `logTail` |
| `timedOut` | the container ran past the time limit | |
| `invalidOutput` | the runner's or the node's check of `/out/result.json` failed | `message` |
| `failed` | `reason`: `noEnd`, `noEndFile`, `endMismatch`, `outputs`, `badInput`, `programFailed`, `runnerFailed` or `container` | `reason`, `message`, `code`, `kind`, `logTail` |
| `stopped` | the container, or the runner, was stopped | |

Every run whose container started also has `outputs` (the output store's key of its `/out`) and, from `end.json`,
`usage` (tokens and cost), `session` (the agent program's session id; its file is `/out/session/<session>.jsonl`),
`model` and `lastSeq`. The node checks `result.json` again, as the agent can write `/out`: at most 64 KiB, no NUL in a
string or key, at most 32 levels deep, valid against the schema. The run reads `end.json` and `result.json` only after the output store's listing shows
them at most 64 KiB, so an agent cannot make the node hold a large file: a larger `end.json` is `failed` with
`noEndFile`, a larger `result.json` `invalidOutput`. A text from `end.json` loses NUL characters and is cut
at 1 KiB. An `end.json` whose outcome's exit code (0 `completed`, 2 `badInput`, 3 `programFailed`, 4 `invalidOutput`, 5
`stopped`, 6 `runnerFailed`) is not the container's is `failed` with `endMismatch`: the agent wrote it before the runner
failed. `noEnd` is a container whose end did not come within the time limit plus 90 minutes, such as one pinned to a node
that died; the run then sends it `Remove` and gives the pools back. `outputs` is an output store that failed three reads,
a second apart; the files stay for the caller.
**Caveats.** `RunOutcome` and `EndReason` are `non_exhaustive`: `budgetExceeded` comes with the door. A large `/out` can
lose `end.json`, as the copy keeps Docker's archive order and stops at its limits: the run then answers `noEndFile`.

## 3. The agents guide: pools and cancel

**Where.** The same guide, a section `Pools and cancel`.
**Text.** `AgentRuns::with_permits(Permits::named("agents"))` and `with_placement(Placement::named("dockers"),
["docker"])` make each run hold a permit and a place while its container lives (ADR 0091), and pin the container to the
granted node. A run that is refused a permit or a place answers `notStarted` with the reason `pool`. A run saves the pools
at its start, so a host that restarts with other pools changes no run that is under way. A cancel is a flow's cancel:
the run ends cancelled, not with a `RunEnd`. Its cleanup sends the container `Stop` when the container was started and
its end had not come, waits for that end, so the pools stay held while the container runs, then sends `Remove` and
gives the place and the permit back.
**Caveats.** The cleanup's wait starts afresh at the cancel, with its own time limit plus 90 minutes: a container that
never ends after a late cancel holds the pools up to about twice the main deadline from the run's start.

## 4. The agents guide: versions

**Where.** The same guide, near hosting.
**Text.** Both types' version is the host's `Runs::VERSION` (1 by default) plus `AGENTS_VERSION`, Cicada's part (0 now).
Cicada raises `AGENTS_VERSION` when the spec, `RunEnd` or the container's request change, as it raises `FLOW_VERSION`
for flows; a host raises its `VERSION` only for its own reasons. The flow's base version is `FLOW_VERSION` and the
container's `CONTAINER_VERSION`, as for every flow and container job.

## 5. The dependency rule

**Where.** `docs/architecture.md`, the `cicada-containers` row of the crates table (`no library crate depends on it,
which the gate checks`), and the `cicada-agents` row once it has one; `AGENTS.md`, the Map rows of
`crates/cicada-containers` (`no other library crate depends on it`) and a row for `crates/cicada-agents`.
**Text.** No library crate depends on `cicada-containers` but `cicada-agents`, whose run is a container job (ADR 0097);
the gate checks it. The `cicada-agents` row: the agent run (ADR 0097): `spec` (`RunSpec` and its own check), `policy`
(`RunPolicy`, `Resolved` and their types), `catalog` (`Catalog`), `run` (`Runs`, `AgentRuns`, the flow `AgentRun`),
`container` (the container job `AgentContainer`), `end` (`RunEnd` and how a run ended); tests in `tests/run.rs`, with a
test host's contracts in `tests/contracts`. It depends on `cicada-actors`, `cicada-containers` and `cicada-sandbox`
(without its `cli` feature).

## Blocking

None.

## Status

Checks run on the branch: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test -p cicada-agents --all-features` (44 passed); `cargo test --workspace` before the review fixes (4667 passed, 0 failed); `cargo test -p cicada-examples --test docs` (11) and `--test skill` (18); `bash scripts/ci/dependency-trees.sh`; `cargo deny check advisories`; `openspec validate agent-run --strict`. All prose above is proposed text; none of it is written yet. The
guide's Rust blocks need a doctest wrapper of the docs session's choosing (the hosting block compiles as the doc example
of `AgentRuns`).
