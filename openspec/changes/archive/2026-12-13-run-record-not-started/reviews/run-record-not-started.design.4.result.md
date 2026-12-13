Verdict: ready for tasks

## Blocking findings

None.

## Notes

1. spec.md, second requirement: the version raise and "A rolling upgrade" sit under a requirement whose path adds no step (decision 1a). "With this change" and "one higher" read wrong once archived. Move them to the first requirement, or their own, and name `AGENTS_VERSION` 4.
2. Decision 1a does not say where `outputs` is set: in `decide` (inside the saved `read` step) or after it. Name the place. Name also the tests it changes: `end.rs` `the_containers_end_decides_first` (asserts `outputs: None`) and `tests/run.rs` `the_run_and_its_container_have_their_contracts` (`AGENTS_VERSION == 3`).
3. Tests replay a 0.37.0 main journal, but no cleanup journal. Add a 0.37.0 cleanup parked at `permit:wait` or `doorEnd`, replayed through to `forget`. Decision 1 wording: without a permit pool, `forget` follows `place`.
4. Docs handoff misses three places. Agents guide: "Pools and cancel" (a cancel before the container removes the record) and the bullet "The record". Upgrade guide: the rolling-upgrade and no-rollback paragraph, as 0.37.0's section has.
5. Leak 1 (`outputsUnavailable` after a write that landed) closes without a new step: that end can name `outputs`, as `setup` gives the key. This matches decision 2's meaning ("this key may hold something"). See Q1.

## Questions for the owner

- Q1: Should the `outputsUnavailable` end name `outputs`? My pick: yes. It costs one line and one test.

## What I did not check

I built and ran nothing. I did not read earlier review rounds. For a replay that stops short of a journal entry, I relied on ADR 0080 and the `Step::replaying` rustdoc, not on the runner's code. I did not check E2E or Docker.
