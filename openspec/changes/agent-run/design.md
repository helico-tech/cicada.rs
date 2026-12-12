# Design

The run of ADR 0097 (part 3 and 4): a flow under the host's type name that checks a spec, runs one agent container on
no network as its child, reads how it ended, and answers once with `RunEnd`. Built on `agent-spec`, the container
actor (ADR 0057, 0085), the pools (ADR 0091) and `cicada-sandbox`'s container contract. Version: 0.36.0, nothing
breaks; a new flow contract.

## Decisions

1. **Dependencies.** `cicada-agents` gains `cicada-actors`, `cicada-containers` and `cicada-sandbox` (with
   `default-features = false`, for `RunFile`, `RunnerEnd` and `Usage`, so the container contract has one source). ADR
   0097 decided the dependency on `cicada-containers`; `scripts/ci/dependency-trees.sh` exempts `cicada-agents` alone.
   `MountKind` and `Pull` of `agent-spec` map onto the container crate's.

2. **Names from the host.** A host implements `trait Runs { const TYPE; const CONTAINER_TYPE; const VERSION = 1 }`,
   and gets two types: the flow `AgentRun<R>` (`R::TYPE`, input `RunRequest {spec, author}`, output `RunEnd`) and the
   container job `AgentContainer<R>` (`R::CONTAINER_TYPE`). `AgentRuns::<R>::new(policy, runtime, settings, outputs)`
   holds what both share (the container settings' prefix names the container, and the output store is where the run
   reads `/out`), and gives `flow()` and `containers()` to host. Not taken: one type name with a suffix (no const
   string joining in stable Rust).

3. **The steps.** `check`: the policy again, the answer journaled; a `Refused` answers `refused`, `Unavailable` fails
   the step, which the flow's retry policy retries (agent-spec's finding; the run itself never retries a run). Then
   `permit` and `place` when the host gave pools (`take_permit`, `take_place` with the host's needs), a refusal or a
   `gone` answering `notStarted`. Then `start`: the container child, keyed by the run's own key (the type tells them
   apart, as `actor-child-key` allows), `pinned_to` the place's node when there is one, with
   `StartWithReply`; `wait` for its `ContainerEnd`; `read`: `end.json` and `result.json` from the output store; then
   `remove` and the pools given back, and the answer. Without pools the container is not pinned: one node, or one
   Docker, as for any container job. No labels: the child link finds the container.

4. **The container.** `AgentContainer` builds the spec from `{spec, resolved}`: the resolved image and pull; network
   `None`; the mounts read-only at their targets; `cpu_millis`, `memory_bytes` and the timeout from the limits;
   `drop_all_capabilities`, `no_new_privileges`, `pids_limit` 512; `init` off, as the runner is process 1. Its inputs:
   `/in/run.json` (a `RunFile` of format 1, the checkout's `from` the mount's target), `/in/instructions/<name>`,
   `/in/skills/<skill>/<path>` and `/in/<input>`; the image owns `/work` and `/out`. Its outputs: `/out`, at most the
   limit's `outputBytes`. `MAX_TURN` 35 minutes, for a pull of a large image. A read-only root is left to
   `container-runsc`.

5. **`RunEnd`**, flat like `ContainerEnd`: `outcome` (`completed`, `refused`, `notStarted`, `timedOut`,
   `invalidOutput`, `failed`, `stopped`; `non_exhaustive`, `budgetExceeded` comes with the door), and the fields each
   needs: `result` and `summary` (`end.json`'s message, cut at 4 KiB); `refusal`; `code`, `kind` and `reason` with
   `logTail` (the container end's logs) for `failed` and `notStarted`; and for every run that started: `usage`,
   `session`, `outputs` (the output store's key) and `lastSeq`.

6. **How it ended**, the first that applies: the container `failed` with `notStarted` → `notStarted`; another
   `failed` → `failed` with its kind; `timedOut` → `timedOut`; `stopped`, or the runner's `stopped` → `stopped`;
   `end.json` missing or not a `RunnerEnd` → `failed` with the exit code; the runner's `badInput`, `programFailed`
   or `runnerFailed` → `failed` with its outcome as the reason; `invalidOutput` → `invalidOutput`; `completed` →
   the result checked again on the node against the spec's schema (the agent can write `/out`), at most 64 KiB as it
   lives in the run's state, then `completed`, else `invalidOutput`.

7. **Cancel.** `on_cancel` sends the container `Remove` when the start was sent, then gives back the place and the
   permit. The container stops within its `stop_grace`; a new run may be placed in that window.

## Breakage

- Nothing breaks. A new flow contract for a host's types: a test `Runs` type's contract snapshot in
  `crates/cicada-agents/tests/contracts`.
- Handoff: the run in the crate's guide (hosting, a command run, `RunEnd`, cancel, pools), the dependency rule in
  `docs/architecture.md`.
