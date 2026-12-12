Verdict: not yet

## Blocking

1. **The rule for picking messages contradicts the code** (`design.md`, Decision 1). Each hidden message causes what an operator traces. `Tick` sends `Run` (`scheduler.rs`, `handle`). `Check` queues the `silent` `Alert` (`placement.rs`, `check`). `Offer` queues the `back`, `conflict` and `full` alerts, and its turn can grant a waiting ask, which sends `Notify` (`offer`, `grant_waiting`). The container's `Poll` sends progress and the end, or the flow reply (`actor/mod.rs`, `progress`, `record`). The node-down `Poll` publishes `NodeDown` itself (`node_down.rs`, `publish`). So the chain still breaks, one level higher than the design fears for `Run`. Pool alerts and the node-down publish carry no correlation id, so nothing else links them back. Fix: get the owner's answer to Q1. Then rewrite the rule and Breakage to name this loss, add a scenario ("the cause of a `Run` answers 404"), and put it in the handoff.
2. **"A lookup by id still answers" is false** (Decision 2). The minimal record only serves dedup. `Store::status` returns `None` for a hidden outcome. `System::caused_by` then answers `None`, so both `cicada get message` and `cicada get caused` say not found. `core.md` § Message persistence says "A hidden outcome returns 404". Fix: replace the sentence with that behaviour.

## Notes

1. A failed record catches less than the design suggests. Container runtime errors, a container's `failed` end, node-down read problems and a `Check` that marks a node silent all end `done`. Decision 3's failing test cannot be written as described: a `Check` turn has no probe, and `TestActors` cannot inject faults. Instead, assert the armed timer's `retention` in the mailbox, rely on the S10 conformance tests, and replace the scenario "A failed timer stays".
2. The requirement belongs in the `scheduler`, `placement-pool`, `container-actor` and `node-down-alerts` specs, not in `outcomes-listing`.
3. The upgrade is safe: `turn.cancel` ignores an id that is not pending. The size is fine: each actor sends its timer from one `arm` function, and `member.rs` sends the `Offer`.

## Questions for the owner

- Q1: Do you accept the 404s from blocking 1? My pick: yes, named in the guide. The other option is `Keep::last(n)`: it keeps the newest links, but a pool's `Offer`s and `Check`s share the count n, and each container keeps n rows.

## Not checked

The Factory figures, `heartbeat_watch`, and whether the scheduler's correlation id can be searched.
