# Docs handoff for sandbox-door-container

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

Each Claude Code run (a `claudeCode` spec with an LLM section) now starts its door in a container of its own before
its agent, on the run's network as `door` and on the catalog's egress network, and stops and removes it after the
agent. The agent does not use the door yet (`sandbox-door-llm` points Claude Code at it). The real key comes from the
host's `SecretStore`, read by the run before its pools and again by the door's container at its create; it is never
stored. A `command` run has no door.

Public items, all in `cicada-agents`:

- `DoorContainer<R>`, the container job of the doors, with `DoorContainer::new(secrets: Option<Arc<dyn SecretStore>>)`;
  `DoorRequest` (`#[non_exhaustive]`: `network: RunNetwork`, `token`, `llm: ResolvedLlm`, `time`) with
  `DoorRequest::new`.
- `Runs::DOOR_TYPE`, a new associated constant with a default: `R::TYPE` followed by `.door`
  (`factory.agent-run.door`), joined at compile time; past 128 bytes it fails to compile, and the host sets its own.
- `AgentRuns::door()`, the door's actor type to host; `AgentRuns::with_secrets(store)`, the runs' secret store.
- `EndReason::Door` (`door`): `notStarted` when the key cannot be read; `failed` when the door ended by itself.

The run's new steps, in its journal: `secret` (right after `check`), `door` (after the pools, before `start`),
`doorStop`, `doorEnd` and `doorRemove` (after the agent, on `noEnd` and on cancel). A run set up before 0.37.0 has no
door.

Proven by `crates/cicada-agents/tests/run.rs`: `a_claude_code_run_starts_its_door_before_its_agent`,
`the_door_type_defaults_to_the_runs_type_with_door`, `the_door_is_stopped_after_the_agent_and_both_are_removed`,
`a_missing_secret_ends_the_run_before_its_pools`, `a_run_replayed_after_its_secret_step_keeps_its_token`,
`a_run_set_up_before_the_upgrade_or_checked_without_a_section_has_no_door`, `a_command_run_has_no_door`,
`a_cancel_before_the_agent_stops_and_removes_the_door`, `a_cancelled_run_stops_and_removes_its_door_too`,
`a_run_without_its_agents_end_stops_and_removes_its_door`, `a_door_that_does_not_end_is_removed_and_the_run_answers`,
`a_door_that_ends_by_itself_fails_a_run_that_did_not_complete`, `a_run_failed_by_its_door_keeps_the_agents_changes`,
`an_orphan_watch_of_the_agents_does_not_report_a_door` and the contract snapshot `tests/contracts/test.agent-run.door.json`; the unit test
`a_door_that_ended_by_itself_fails_a_run_that_did_not_complete` in `crates/cicada-agents/src/end.rs`; the rustdoc of
`Runs` (the default `DOOR_TYPE`) and of `AgentRuns` (hosting `runs.door()`); and the E2E step
`a_claude_code_runs_door_answers_on_its_run_network_only` of `AgentRunDockerTest`. No guarantee row changes; no
doctest of the guides breaks (the guide's host block still compiles without `runs.door()`).

## 1. Hosting the door, for the agents guide

**Where.** `docs/guide/agents.md`, `Running a run`: the paragraph before the host block, the block itself, and the
numbered list of what a run does.
**Text.**

- A host of Claude Code runs hosts three actor types: `runs.flow()`, `runs.containers()` and `runs.door()`, the runs'
  doors. The block becomes, with the secret store from Docker's or Kubernetes' secret folder:

  ```rust
  let runs = AgentRuns::<FactoryRuns>::new(
      Arc::new(Catalog::new(config)?),
      Arc::new(DockerRuntime::connect()?),
      ContainerSettings::new("agent-")?,
      Arc::new(FolderOutputStore::new("/var/lib/factory/outputs")),
  )
  .with_secrets(Arc::new(FolderSecrets::new("/run/secrets")));
  let node = ActorSystem::builder(store).host(runs.flow()).host(runs.containers()).host(runs.door());
  ```

  (`FolderSecrets` joins the `use cicada_agents::{…}` line; the rustdoc of `AgentRuns` hosts `runs.door()` the same
  way.)
- The list of steps gains, for a `claudeCode` run with an LLM section: after the check, "it reads the section's
  `keySecret` from the secret store once, without keeping it, and saves a random run token; without a store, without
  the secret, or on the store's error it answers `notStarted` (`door`), naming the secret and the error, before any
  pool is asked"; after the pools, "it creates and starts its door as its child, pinned like the container, and goes on
  without waiting for it to be up"; after the container's end, "it stops the door and waits for its end at most 2
  minutes"; and in the last step "it removes the container, then the door".
- `Versions`: the door's type has the same version as the run's and the container's, `Runs::VERSION` plus
  `AGENTS_VERSION`. Its name is `Runs::DOOR_TYPE`, by default the run's `TYPE` followed by `.door`.

**Caveats.** Every node that hosts the run type or the door type needs the secret store: the run reads the secret on
its own node, the door's container on the door's. A host that does not host `runs.door()` leaves each Claude Code run
waiting 2 minutes for a door that never ends after its agent. The key is in no state, journal, request or log: only
in the door's tmpfs while it runs.

## 2. The door's container, for the agents guide

**Where.** `docs/guide/agents.md`, after the paragraph `**The container.**` of `Running a run` (a new paragraph
`**The door.**`), or in `Claude Code in the run`.
**Text.**

- The door's container runs the LLM section's `image` (the `door` target of `images/agent/Dockerfile`), as user 10001
  whatever the image says, on the run's network as `door` and on the section's `egressNetwork`, both joined at its
  create, with the section's `doorLimits`, all capabilities dropped, `no_new_privileges`, at most 512 processes and no
  init process. Its timeout is the run's time limit plus 90 minutes, as long as the agent may live.
- Its inputs are two secret files on a tmpfs at `/in`, owned by 10001, written at its start: `/in/door.json`, the
  door's config with the run token and `keyFile` `key`, and `/in/key`, the real key.
- Its container is named after the agent's prefix with `door-`: `agent-door-3f2a…` for the agent `agent-3f2a…`. An
  `OrphanWatch` or a `LogArchiver` of the agents' prefix never takes a door; a host that watches the agents for
  orphans watches the doors with an `OrphanWatch::<DoorContainer<R>>` of the prefix `<prefix>door-`. The door has no
  output store and no log archiver: a failed door's log tail is in its end.
- Its settings are the agents' with a stop grace of at least 10 seconds, above the door's own 5 and its last write of
  `/out/usage.json`.
- An operator's own door image needs `/out` writable by uid 10001, `/bin/sh`, `dd` and `chmod` for the secret files,
  and the `door` target's entry point, `cicada-sandbox door --in /in --out /out --listen door:8080`: the door listens
  only where `door` resolves, on the run's network.

**Caveats.** A missing egress network fails the door's create like any runtime error the runtime does not class: it
is retried until the door ends `failed` (`runtimeErrors`, about 6 minutes with the default settings). When the agent
ends first, the run's stop ends the door `stopped`, and the cause is only in the node's log, until `sandbox-door-llm`
makes the runner wait for the door. Create the egress network before the first run.

## 3. How a run ends: the reason `door`

**Where.** `docs/guide/agents.md`, `How a run ends` (the table or list of reasons).
**Text.** `door`: `notStarted` when the door's key could not be read (no secret store on the node, no such secret, or
the store's error; the message names the secret); `failed` when the door ended by itself (`exited`, `failed` or
`timedOut`, not stopped by the run) and the agent ended otherwise than `completed` or `notStarted`: then `code`,
`kind`, `message` (`the run's door ended by itself: …`) and `logTail` are the door's, and `outputs`, `usage`,
`session`, `model`, `lastSeq` and `changes` the agent's. A `completed` run stays `completed`; `notStarted` and `noEnd`
keep their own reasons, as a caller may retry them.

## 4. Pools and cancel

**Where.** `docs/guide/agents.md`, `Pools and cancel`.
**Text.** The pools stay taken until both the container and the door are removed. A cancelled run stops both, waits
for the container's end as long as the main wait does and for the door's at most 2 minutes, then removes both and
gives the pools back; a run cancelled between its door and its container stops and removes the door alone.

## 5. The upgrade step

**Where.** `docs/how-to/upgrading.md`, `Upgrade to 0.37.0` (with the other steps of 0.37.0).
**Text.** Host the doors: `.host(runs.door())` beside `.host(runs.containers())`, and give the runs the secret store
with `AgentRuns::with_secrets(Arc::new(FolderSecrets::new("/run/secrets")))` on every node that hosts the run or the
door type. Put the LLM's key in the store under the catalog's `keySecret`, and create the catalog's egress network on
each Docker host. Runs set up before the upgrade go on without a door. If the host watches its agent containers with
an `OrphanWatch`, add one of `DoorContainer<R>` with the prefix `<prefix>door-`.

## 6. The map and the architecture

**Where.** `AGENTS.md`, the row `crates/cicada-agents`; `docs/architecture.md`, the row `cicada-agents`.
**Text.** `AGENTS.md`: add `door` (`DoorContainer` and `DoorRequest`, the door's container job, ADR 0097 part 7) to the
modules of `crates/cicada-agents`, and `secret` (`SecretStore`, `FolderSecrets`) if it is not there yet.
`docs/architecture.md`: a Claude Code run also runs its door (`DoorContainer`, a container job on the run's network as
`door` and the egress network, with its config and key as secret files) as a child, started before its agent and
stopped, awaited at most 2 minutes and removed after it; the run reads the key's secret before its pools and ends
`notStarted` (`door`) without it. The three types' version is `Runs::VERSION` plus `AGENTS_VERSION` (3 since 0.37.0).

## Blocking

None.

## Status

Base: `main` at `965cc09f`. Round 1 (review notes, no behaviour change): `cargo fmt --all --check`; `cargo clippy -p
cicada-agents --all-targets --all-features -- -D warnings`; `cargo test -p cicada-agents --all-features` (119 passed);
`cargo doc -p cicada-agents --no-deps` with `-D warnings`; `cargo test -p cicada-examples --test docs`. The first round
on `b584c819` also ran `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` with
PostgreSQL (5073 passed, 0 failed), `bash scripts/ci/feature-builds.sh`, `openspec validate sandbox-door-container
--strict` and the E2E class `AgentRunDockerTest` on Docker 29 (8 steps passed).
All the text above is proposed; none is written.
