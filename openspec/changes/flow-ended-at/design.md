# Design

Every flow run records when it ended, as `removesAt` records when it goes (ADR 0101). Split from
`flow-runs-projection` (its design review 1, B1 and B2). Version: a minor version, as it breaks (`CHANGELOG.md`'s rule
for 0.x).

## Decisions

1. **The field.** `FlowState::ended_at: Option<Timestamp>`, `endedAt` on the wire as an RFC 3339 string, as
   `removesAt` is: absent reads `None` and is not written. The turn that moves a run to `done`, `cancelled` or
   `failed` sets it to that turn's time (`turn.now()`, the store time of its claim), once; a later turn of an ended run
   (a `Continue`, a late reply, `Remove`) does not change it. Not taken: the time of the last turn, which moves with
   every later turn and which `SourceActor` leaves out (`app-projections` decision 1).

2. **The state check** refuses `endedAt` on a run that is `running` or `cancelling`, as it refuses `removesAt`
   (`!ended && removes_at.is_some()`); an ended run without it is valid, as every run that ended before this version
   has none (review note 3).

3. **`FLOW_VERSION` 2** (ADR 0100). `FlowState` changes, so Cicada's base version of every flow rises: each flow
   replaces its registration in a rolling upgrade with no host action, and a node of an older version stops claiming
   flow turns once a newer one registered. The constant's rustdoc gains the line for 2. Cicada still reads every flow
   state saved since 0.17.

4. **ADR 0106**, "A flow run records its end", proposed, as ADR 0093 did for a journal entry's time: the field, its
   rule and the raise. Its row in the ADR index.

5. **`flow-keep`'s notes**, in `crates/cicada-actors/src/flow.rs`: three rustdoc lines rewrapped at 120 columns;
   `FlowMsg`'s rustdoc names `Remove`; `Flow::keep`'s rustdoc says that a run whose saved route belongs to a flow
   (`reply.run` set) has no removal.

## Tests

The field set by each end (done, cancelled, failed) on virtual time, unchanged by a later turn; the state check; a
state saved without it read as `None`; an upgrade from a registration of base version 1 (the 0.35.0 one), next to
`examples/tests/flow_onboarding.rs`'s case from base 0.

## Breakage

- **BREAKING**: `FlowState` literals with all fields; every flow type's contract hash. The snapshots written again
  (`CICADA_UPDATE_CONTRACTS=true`): `crates/cicada-actors/tests/contracts`, `crates/cicada-agents/tests/contracts/
  test.agent-run.json`, `sample-service/tests/contracts/e2e.flow.json` and `flows.onboarding.json`; no flow contract
  is in `docs/reference/contracts`. The E2E suite's flow steps run on the new version in the batch gate.
- Handoff: the upgrade guide (the raise, as for 0.35.0: re-record the flow snapshots, older nodes stop claiming flow
  turns), `endedAt` in the actors guide's flow state, the flow row of `docs/architecture.md`.
