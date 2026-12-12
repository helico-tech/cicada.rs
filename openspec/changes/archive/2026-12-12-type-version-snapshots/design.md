# Design

`type-versions` lets a newer version of a type take over. This change makes the contract snapshots ask for a raised
version when a contract changed, so the mistake shows in a test run and not at a deploy, and gives the two host-named
types whose contract Cicada co-writes, flows and container jobs, the base version Cicada owns. It builds on [ADR 0100](../../../docs/adr/0100-a-version-per-type.md) and changes no contract:
every hash stays, so no consumer acts on it. No new ADR.

## Decisions

1. **The snapshot file keeps its format.** Since `type-versions` a contract's JSON holds `"version"` and
   `"baseVersion"` when they are not 1 and 0, so a snapshot of a raised version records it with no new field, and a
   snapshot written before reads as version 1 and base 0. Not taken: a separate `version` entry (two places for one
   number).

2. **`check_contracts` (and `assert_contracts_match`) apply the rule of ADR 0100 when a hash differs.**
   - Both numbers equal: fail, also in update mode: `billing.invoice: the contract changed and its version did not;
     raise VERSION to 2, or give the type a new name (delete the snapshot to record a new type)`.
   - A number lower, or one higher and one lower: fail, also in update mode, naming both pairs.
   - None lower and at least one higher: fail outside update mode as today (`the contract changed with version 2;
     run with CICADA_UPDATE_CONTRACTS=true to record it`), and update mode records it.
   A missing snapshot is still written; an equal hash still passes. Not taken: passing a raised version without an
   update (a snapshot is a record to commit); refusing in update mode only (a test run without it should say the same).

3. **Ready-made references follow the same rule.** `check_references` in `crates/cicada-actors/tests/wire_formats.rs`,
   which compares the text of `docs/reference/contracts`, refuses with update a changed hash whose numbers were not
   raised, with the same message, through one shared function of `cicada-test` (`version_problem(old, new)`, public,
   returning the sentence or none). The ready-made actors keep version 1: no contract changes here.

4. **Flows.** `Flow` gains `const VERSION: u32 = 1`, which `FlowActor` passes as `Actor::VERSION`. `FlowActor` sets
   `Actor::BASE_VERSION` to `cicada_actors::flow::FLOW_VERSION`, a public constant that is 0 now, with rustdoc: the
   version of Cicada's whole part of a flow's contract (its messages, and its state besides the host's input and
   output); Cicada raises it when that part changes (`flow-keep` will), and a host never needs to. A flow written today
   keeps its hash. Not taken: `JOURNAL_VERSION` (the messages count too, review B2); starting at 1 (every flow's hash
   would change with this release).

5. **Container jobs (review B1).** `ContainerJob` gains `const VERSION: u32 = 1`, which `ContainerActor` passes as
   `Actor::VERSION`, and `ContainerActor` sets `Actor::BASE_VERSION` to `cicada_containers::CONTAINER_VERSION`, 0 now,
   with the same rustdoc for Cicada's part of a container job's contract (`ContainerState`, `ContainerMsg`). Its
   fixture check (`check_fixture` in `crates/cicada-containers/tests/actor.rs`) goes through `version_problem`. A job
   written today keeps its hash. Not taken: leaving containers for later (a host's snapshot update would then ask to
   raise a `VERSION` it cannot declare, and a change of `ContainerState` would still stop every node).

6. **The ready-made actors keep version 1**, the default: no contract changes here; their next change raises it, and
   the reference check of decision 3 asks for that.

## Breakage

- No code breaks: `Flow::VERSION` and `ContainerJob::VERSION` have defaults; every hash and reference file stays. A
  host loses one thing: `CICADA_UPDATE_CONTRACTS=true` no longer records a changed contract at the same version. The
  changelog says so, under Changed.
- No doctest, link, guarantee row or skill route changes; the builder confirms with the `cicada-examples` doc, docs
  and skill tests.
- Handoff: the actors guide (a flow's `VERSION` and `FLOW_VERSION`), the containers guide (`ContainerJob::VERSION`
  and `CONTAINER_VERSION`), the core guide's contract snapshot section (what the check asks), the upgrade guide
  (0.34.0: update mode refuses a same-version change), section 6 of `skills/cicada/SKILL.md` ("add or update its
  contract snapshot": raise the version first).

## Design review

Round 1 (`type-version-snapshots.design.1`, not yet): B1 container jobs are in (decision 5); B2 `FLOW_VERSION` covers
Cicada's whole part; B3 scenarios for one number higher and one lower, and for a ready-made reference. Taken from the
notes: the lost update-mode rewrite in the changelog, upgrade guide and skill; "none lower and at least one higher";
the ready-made actors keep 1 (decision 6); `version_problem` in the spec. The reviewer's question (containers here or
later) was decided in the loop: here.
