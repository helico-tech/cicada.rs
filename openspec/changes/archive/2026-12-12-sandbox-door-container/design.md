# Design

A Claude Code run starts the door (ADR 0097, part 7) in a container of its own, before the agent, on the run's network
(`sandbox-network`) and the operator's egress network, with the image of `sandbox-door-image`, the config of
`Resolved.llm` (`sandbox-door-catalog`) and the real key as secret files. The agent does not use the door yet;
`sandbox-door-llm` points Claude Code at it. Version: the next minor, after `sandbox-network`. The image target and the
`--listen` name were split into `sandbox-door-image` after design review 4.

## Decisions

1. **The door's container.** A container job `DoorContainer`, hosted through `AgentRuns::door()` beside `containers()`,
   under `Runs::DOOR_TYPE`, a new associated constant whose default joins `R::TYPE` and `.door` at compile time (a
   `const fn` into a buffer of 128 bytes, a compile error past that; a host may set its own), so no host's `Runs` breaks
   (round 4, note 4); the version `R::VERSION` plus `AGENTS_VERSION` as the agent's container, and the actor key of the
   run's saved random id (`Setup.container`, the agent's key), never the run's own key. Its containers are named
   `<prefix>door-<id>`, the settings' prefix (as `agent-`) followed by `door-` and the id, as `agent-door-3f2a…`, so the
   container actor's prefix label tells doors and agents apart: an `OrphanWatch` of either type reports only its own,
   and `AgentRuns`' log archiver, which works by the agent's prefix, never takes a door's logs. Its request holds the
   run's network, the egress network, the run token, `ResolvedLlm` and the run's time limit; never the key, and no
   `DoorFile` (it has no schema): `inputs` builds `/in/door.json` from them (`keyFile: "key"`) and reads the secret at
   create time for `/in/key`, both as secret files on a tmpfs at `/in` owned by uid 10001, and the spec's `user` is
   `10001`, whatever the operator's image says (round 4, note 5), so the key is in no state, journal or log. Its
   `networks` is the run's network (`sandbox-network`: the last container of the run removes it); it joins the run's
   network with the alias `door`, and the egress network, both at create, so `door` resolves when the door starts and
   looks it up once (`sandbox-door-image`). Its `timeout` is the run's time limit plus `END_ROOM`, as long
   as the agent may live. It is hardened as the agent is (capabilities dropped, `no_new_privileges`, a pids limit), with
   `ResolvedLlm`'s door limits. A missing egress network fails the door's create like any runtime error the runtime does
   not class: it is retried until the door ends `failed` (`runtimeErrors`, about 6 minutes with the default settings);
   when the agent ends first, the run's `Stop` ends the door `stopped` and the cause is only in the node's log, until
   `sandbox-door-llm`'s runner, which waits for the door's `/ready`, fails the agent with it (round 5, note 4). One turn
   of the door may take `CONTAINER_MAX_TURN`, as the agent's (a slow pull). `door()` keeps no output store and no log
   archiver: a failed door's log tail is in its end, as for any container; `sandbox-door-usage` gives it a store to
   read `usage.json` (round 5, note 3).
   The run token is random per run, made inside the `secret` step and returned by it, so the journal keeps it and every
   turn's replay and `sandbox-door-llm`'s step for the agent read the same token; a `Step::request` keeps neither its
   message nor a value made around it (round 4, B1). It is in the door's request too: the agent will hold it anyway. The
   secret is read on the flow's node and again on the door's: every node that hosts either type needs the secret store
   (the handoff says so; round 3, note 2).

2. **The run's steps** (step ids, kept in journals: `secret`, `door`, `doorStop`, `doorEnd`, `doorRemove`). `Setup`
   gets `door: bool` (`serde(default)`), true in every run this code sets up, and the door's steps run only when it is
   true, the spec's harness is `claudeCode`, and the journaled `Resolved` has `llm`: a run set up before the upgrade
   replays as before, whichever release brings `sandbox-door-catalog` (round 3, note 1), and a `command` run never
   gets a door, whatever a host's policy answered (round 4, B2; `sandbox-door-catalog`'s check also drops it).
   `AgentRuns::with_secrets(store)` hands the run its secret store (moved here from `sandbox-door-catalog`).
   - `secret`, right after `check` and before the pools (round 5, note 1): reads the secret once from the store, without
     keeping it, makes the run token, and journals whether the secret was there and the token. A missing secret, no
     store, or an error of the store (`SecretError`, as a bad name or a failed read) ends the run `notStarted` with the
     reason `door` (`EndReason::Door`) and a message naming the secret and the error, before any pool is asked, and
     makes no container (round 3, B1).
   - `door`, after the pools and before `start`: creates and starts the door child, pinned to the place's node like the
     agent, and goes on: the container actor answers only at the end, so the run does not wait for the door to be up
     (`sandbox-door-llm`'s runner waits for its `/ready`). The journal holds `door` before `start`; the two containers'
     first turns run in any order (round 5, note 2). The run then waits for the agent's end as now.
   - After it, and on the `noEnd` and cancel paths: `doorStop` sends the door `Stop`, and `doorEnd` waits for the
     door's end for at most 2 minutes, well past its `stop_grace` of 10 s; when that wait ends without it, the run goes
     on, and `doorEnd`'s journaled result says it timed out, so it is reported once, not on each replay (round 3, B2;
     round 5, note 5). Then the run removes the agent and, with `doorRemove`, the door; `Remove` stops a door that has
     not ended with its stop grace. `on_cancel` looks at `door` as at `start`, so a cancel between the two steps stops
     and removes the door too (round 3, note 3).
   - A door that ended by itself, an end other than `stopped` (`exited`, `failed` or `timedOut`), makes a run whose
     agent ended without completing end `failed` with the reason `door`: its `RunEnd` takes `code`, `kind`, `message`
     and `logTail` from the door's end, as the door's log holds why it failed (an exit 2 for bad input), and keeps the
     agent's `outputs`, `session`, `usage`, `model`, `lastSeq` and `changes` (round 5, B1); a completed run stays
     `completed`, and the agent's `notStarted` and the run's `noEnd` keep their own reasons, as a caller may
     retry them (round 4, note 1).
   - The pools, once taken, stay taken until both containers are removed. The door's type gets `AgentRuns`' settings
     with a `stop_grace` of at least 10 s, above the door's 5 seconds and its last write. `AGENTS_VERSION` rises, as the
     flow's steps change; the contract snapshots are regenerated.

## Tests

Fake runtime: a `claudeCode` run reads its secret and journals its token before the pools, then journals `door` before
`start`, and the door (`<prefix>door-<id>`, user 10001) runs with the run's network (alias `door`) and the egress
network, `/in/door.json` and `/in/key` as secret files, and no key in any request, state or journal; a turn replayed
after `secret` reads the same token; a missing secret, no store or a store's error ends the run `notStarted` (`door`)
with no container and no pool asked; a `command` run, also under a host policy that answers `llm` for it, and a run
whose journaled `Resolved` has no `llm`, has no door; after the agent the door is stopped, its end awaited, and both
removed, also on `noEnd`, on cancel, and on a cancel between `door` and `start`; a door that does not end in 2 minutes
is removed and the run answers; a run journaled with a `Setup` without `door` replays with no door; a door that ends
`exited` before the agent fails a run whose agent did not complete (`door`, with the door's code, kind, message and log
tail and the agent's outputs), but leaves `notStarted` and `noEnd` as they are; an `OrphanWatch` of the agent type does
not report a door; `Runs::DOOR_TYPE` defaults to `R::TYPE` and `.door`. E2E (`AgentRunDockerTest`): the suite builds the
`door` target of `sandbox-door-image` beside the others; the test creates the egress network with the suite's label, so
its teardown removes it; the suite builds a test image `e2e/images/fake-claude` from the `claude-code` target, whose
`claude` is a script that asks `door:8080/ready` over bash's `/dev/tcp`, again each second for up to 30 s as the agent
may start before the door listens, writes the answer to `/out`, and then sleeps 10 s, while the test inspects the door
container and finds it on the run's network and the egress network (round 4, note 3); the run ends with the door's `204`
in its outputs, and no container or network of the run is left after.

## Breakage

- New public items: `AgentRuns::door`, `AgentRuns::with_secrets`, `DoorContainer`, `Runs::DOOR_TYPE` (with a
  default), `EndReason::Door` (`EndReason` is `#[non_exhaustive]`). A host
  hosts the door type beside the container type, and an `OrphanWatch` of it if it watches the agent's.
- Handoff: the door's type and its prefix for the agents guide, and that every node hosting the run or the door type
  needs the secret store; that a host must host `runs.door()` for Claude Code runs, or each run waits 2 minutes for a
  door that never ends; that an operator's own door image needs `/out` writable by uid 10001 and the fixed `--listen
  door:8080` of the `door` target's entrypoint; the `cicada-agents` row of `AGENTS.md`'s map; the upgrade guide's step
  "host `runs.door()`"; the `cicada-agents` row of `docs/architecture.md`.

## Design review

Round 5 (`sandbox-door-container.design.5`, not yet): B1 a `failed` (`door`) run takes `code`, `kind`, `message` and
`logTail` from the door's end and keeps the agent's results. Notes taken: `secret` before the pools; the journal's order
tested, not the containers'; `CONTAINER_MAX_TURN`, no output store or archiver for the door; a missing egress network's
cause; `containers()`, `Remove`'s grace, the time-out in the journal; the handoff's three lines. No round 6: the fix is
one decision.

Round 4 (`sandbox-door-container.design.4`, not yet): B1 the token made and returned by the `secret` step, so the
journal keeps it; B2 no door for a `command` run whatever the policy. Notes taken: "by itself" is an end other than
`stopped`, and `notStarted` and `noEnd` keep their reasons; the image and `--listen` split into `sandbox-door-image`;
the E2E's fake waits while the test inspects; `Runs::DOOR_TYPE` with a compile-time default; the door's user 10001 and
its `/in` tmpfs.

Round 3 (`sandbox-door-container.design.3`, not yet): B1 a store's error ends the run `notStarted` (`door`); B2 the
container name `<prefix>door-<id>`, the saved random id, the 2-minute wait for the door's end and what follows. Notes
taken: `Setup.door` for runs set up before the upgrade (so the release with `sandbox-door-catalog` needs no tie), the
secret on every node, the pools, the cancel between `door` and `start`, the step ids, `ResolvedLlm` in the request
instead of `DoorFile`, the door type's version, `EndReason::Door`, the E2E's egress network and retries, the upgrade
step, the proposal's sections moved.

Round 2 (`sandbox-door-container.design.2`, not yet): B1 the door's own prefix; B2 a missing egress network is retried
like other runtime errors and seen after the agent's end; B3 too big: the LLM section, the refusals and the secret store
are split into `sandbox-door-catalog`. Notes taken: the door's timeout with `END_ROOM`, `llm.missing` in the run's check
(now `sandbox-door-catalog`'s), the model in `ResolvedLlm`, the door step only with `llm` for an upgrade, the URL rule
outside the `door` feature and the catalog's findings (`sandbox-door-catalog`).

Round 1 (`sandbox-door-container.design.1`, not yet): B1 the LLM section reaches the run in `Resolved.llm`; B2 the flow
reads the secret before any container, does not wait for the door to be up, waits for the door's end after the
agent's, and a door that ends by itself fails a run that did not complete; B3 the door's key; B4 the E2E with a fake
`claude`. Notes taken: the catalog checked by the door's own check, the door's timeout and `stop_grace`, dotted rule
names and `defaultModel`, every address of the name, the requirement on one container modified.
