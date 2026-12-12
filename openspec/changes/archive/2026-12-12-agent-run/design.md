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
   holds what both share (the container settings' prefix names the container; the output store holds `/out`), and
   gives `flow()` and `containers()` to host. Both types' `VERSION` is `R::VERSION + AGENTS_VERSION`, a base version
   Cicada raises (from 0) when the spec, `RunEnd` or the container's request change, as `FLOW_VERSION` does; both
   only grow, so the sum does (review note). Not taken: one type name with a suffix (no const string joining).

3. **The steps.** Flow code branches only on its input and journal (review B3):
   - `setup`: a step that returns the host's pools and needs and a random container id (32 hex digits), journaled,
     so a host that changes its pools, or a reused run key, changes no running run (review B2: the container and its
     outputs are keyed by that id, never by the run's key, which `keep` or a delete can free).
   - `check`: `RunSpec::check`, then the policy, the answer journaled. A refusal answers `refused`; `Unavailable`
     answers `notStarted` with its reason (no retry: the caller retries a run, ADR 0097).
   - `permit` and `place` when `setup` saved pools; a refusal, `cancelled` or `gone` answers `notStarted`.
   - `start`: the container child, `pinned_to` the place's node when there is one, with `StartWithReply`; `end`:
     `wait_timeout` for its `ContainerEnd`. The deadline is the time limit plus 90 minutes, room for two create turns
     of 35 minutes (a slow pull), the stop grace and the copy of `/out` (review round 2); past it the run answers
     `failed` with the reason `noEnd` (a pinned node that died), sends `Remove` and gives the pools back.
   - `read`: `end.json` and `result.json` from the output store, tried three times a second apart within the step,
     then checked as decision 6 says; a store error still there answers `failed` with the reason `outputs` (the files
     stay for the caller).
   - `remove`, the pools given back, and the answer. Without pools the container is not pinned: one node, or one
     Docker, as for any container job. No labels: the child link finds it.

4. **The container.** `AgentContainer` builds the spec from `{spec, resolved}`: the resolved image and pull; network
   `None`; each mount read-only at its target, whatever `read_only` says, and a `bind` source that is not an absolute
   path refused as `notStarted` (agent-spec's review notes); `cpu_millis`, `memory_bytes` and the timeout from the
   limits; `drop_all_capabilities`, `no_new_privileges`, `pids_limit` 512; `init` off, as the runner is process 1.
   Its inputs: `/in/run.json` (a `RunFile` of format 1, the checkout's `from` the mount's target),
   `/in/instructions/<name>`, `/in/skills/<skill>/<path>` and `/in/<input>`; the image owns `/work` and `/out`. Its
   outputs: `/out`, with `outputBytes` as the copy's byte limit. The copy keeps Docker's archive order and stops at
   its limits, so a large `/out` can lose `end.json`: the run then answers `failed` with the reason `noEndFile`. `MAX_TURN` 35 minutes, for a pull of a large image. A read-only
   root is left to `container-runsc`.

5. **`RunEnd`**, flat like `ContainerEnd`, serde and `JsonSchema`: `outcome` (`completed`, `refused`, `notStarted`,
   `timedOut`, `invalidOutput`, `failed`, `stopped`; `non_exhaustive`; `budgetExceeded` comes with the door), and the
   fields each needs: `result`; `refusal`; `code`, `kind`, `reason` and `message` with `logTail` (the container end's
   logs) for `failed` and `notStarted`, where `reason` is a closed, `non_exhaustive` set of names
   (`policyUnavailable`, `pool`, `noEnd`, `noEndFile`, `endMismatch`, `outputs`, `badInput`, `programFailed`,
   `runnerFailed`, `container`) and `message` the free text (review round 2); and for every run that started: `usage` (its own `Usage` type, mapped from the
   runner's), `session`, `model`, `outputs` (the output store's key) and `lastSeq`. No `summary`: the runner writes no
   message (review B5).

6. **How it ended**, the first that applies: the container `failed` with `notStarted` → `notStarted`; another
   `failed` → `failed` with its kind; `timedOut` → `timedOut`; `stopped`, or the runner's `stopped` → `stopped`;
   `end.json` missing or not a `RunnerEnd` → `failed` (`noEndFile`) with the exit code; an outcome whose exit code
   (0 `completed` … 6 `runnerFailed`, `sandbox-runner` decision 7) is not the container's → `failed` (`endMismatch`),
   as the agent can write `end.json` before the runner fails; the runner's `badInput`, `programFailed`
   or `runnerFailed` → `failed` with its outcome as the reason; `invalidOutput` → `invalidOutput`; `completed` →
   the result checked on the node, as the agent can write `/out` (review B1): at most 64 KiB, no NUL in a string or
   key, at most 32 levels deep, and valid against the spec's schema, else `invalidOutput`. Strings taken from
   `end.json` lose NUL characters and are cut at 1 KiB, so nothing the agent writes can stop the run's commit. Both
   files are read only when the output store lists them at 64 KiB or less (`MAX_END_BYTES`, `MAX_RESULT_BYTES`; code
   review note 2): a larger `end.json` is `noEndFile`, a larger `result.json` `invalidOutput`.

7. **Cancel.** A cancel stays a flow's cancel, as for every flow (review Q1, decided in the loop): `RunEnd` is for
   runs that end by themselves. `on_cancel`, when the start was sent: if `main_reply(start)` is still open, it sends
   the container `Stop` and waits on the main `start` request with the same deadline as the main wait, so the pools are
   held while the container runs (review B4); then, whether it waited or not, it sends `Remove` and gives back the
   place and the permit.

## Breakage

- Nothing breaks. A new flow contract for a host's types: a test `Runs` type's contract snapshot in
  `crates/cicada-agents/tests/contracts`.
- Handoff: the run in the crate's guide (hosting, a command run, `RunEnd`, cancel, pools, `AGENTS_VERSION`), the
  dependency rule in `docs/architecture.md` and the `cicada-containers` row of `AGENTS.md`, which says no other
  library crate depends on it.

## Design review

Round 1 (`agent-run.design.1`, not yet): B1 the result and `end.json` checked before they are saved; B2 a random
container id; B3 the pools in the journal; B4 every way out a `RunEnd` or a flow's cancel, a deadline on the wait, the
pools held while the container runs; B5 no `summary`, an own `Usage`. Notes taken: `RunSpec::check` in the run,
`AGENTS_VERSION`, the outputs' order, the wait's deadline, the `AGENTS.md` row. Q1 decided in the loop. Round 2
(`agent-run.design.2`, not yet): the deadline is the limit plus 90 minutes in both waits, with scenarios; notes taken:
the cleanup waits only on an open start, a closed `reason` with a `message`, `noEndFile`, `endMismatch`, three reads.
