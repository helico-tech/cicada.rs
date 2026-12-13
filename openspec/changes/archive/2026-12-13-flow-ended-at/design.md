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

5. **`flow-keep`'s notes**, in `crates/cicada-actors/src/flow.rs`: the three rustdoc lines near 291, 336 and 365
   rewrapped at 120 columns (not the file's other long lines); `FlowMsg`'s rustdoc names `Remove`; `Flow::keep`'s
   rustdoc, which already says a run a flow requested arms nothing, says that a saved run whose route belongs to a
   flow (`reply.run` set) has no removal either (review note 5). Small findings of the same file, taken here as the
   owner does with small findings.

## Tests

The field set by each end (done, cancelled, failed) on virtual time, in the one place every end goes through
(`ended()`, from `settle` and from `fail` in the cleanup), unchanged by a later turn; the state check; a state saved
without it read as `None`; an upgrade from a registration of base version 1: a new fixture
`examples/tests/fixtures/flows.onboarding-0.35.json`, v0.35.0's snapshot (unchanged through 0.36.2), next to the
case from base 0 in `examples/tests/flow_onboarding.rs`, whose helper `an_upgraded_binary_takes_over` takes the base
version it expects instead of asserting 0 (review note 1).

## Breakage

- **BREAKING**: `FlowState` literals with all fields; every flow type's contract hash. The snapshots written again
  (`CICADA_UPDATE_CONTRACTS=true`): `crates/cicada-actors/tests/contracts`, `crates/cicada-agents/tests/contracts/
  test.agent-run.json`, `sample-service/tests/contracts/e2e.flow.json` and `flows.onboarding.json`; no flow contract
  is in `docs/reference/contracts`. The values `CICADA_UPDATE_CONTRACTS` does not rewrite, in
  `crates/cicada-actors/tests/wire_formats.rs`: `FLOW_HASH_OF_0_35_0` stays as the old hash it names, a new constant
  pins the hash of this version, and `assert_eq!(FLOW_VERSION, 1)` becomes 2 (review note 2). The E2E suite's flow
  steps run on the new version in the batch gate.
- Handoff: the upgrade guide (the raise, as for 0.35.0: re-record the flow snapshots, older nodes stop claiming flow
  turns; a Rust pattern naming every field of `FlowState` needs `..`), `endedAt` in the actors guide's flow state and
  its version paragraph (near line 1312: `FLOW_VERSION` is 2, snapshots show `"baseVersion": 2`), the per-version
  upgrade list of `docs/operations.md` (near lines 169–171), the flow row of `docs/architecture.md` (review note 3).

## Design review

Round 1 (`flow-ended-at.design.1`, ready for tasks): notes taken: `cicada-examples` and the base-1 fixture, the
hand-pinned values of `wire_formats.rs`, the handoff's places, the journal requirement modified with `ended_at`, "an
earlier release", the three named lines of decision 5.
