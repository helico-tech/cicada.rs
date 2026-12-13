Verdict: not yet

## Blocking

1. **Door-only cancels keep the record** (design, decision 3, against the spec's "before it asked for its container"). `door` and `start` commit separately. A run cancelled between them has a door but no agent container, so nothing removes the record. `sandbox-door-command` adds doors to `command` runs. Fix: remove when `setup` is saved and there is no `start`. `remove` answers `Ok` on an empty key, so the resolved-check condition can go too.

2. **`notStarted` (`container`): the spec covers it, the design does not.** A container that fails to create ends with no `outputs` (`end.rs` `decide`), so a host that deletes by `outputs` never finds the record. Add a `forget` after `read` for that end, with a scenario, or narrow the requirement. I would add it.

3. **Where `forget` goes in `on_cancel` is not decided.** Replay goes by position. A 0.37.0 cleanup suspended in `give_back`'s pool wait fails for good if `forget` comes before the give-backs, and the permit or place stays taken. State it: last in `on_cancel`, and in main just before the return (after `release(PERMIT)`).

4. **No scenario for the cleanup's failed remove** (it is logged and the run ends cancelled).

## Notes

- Rolling deploy: a 0.37.0 node that replays a journal with `forget` fails the turn ("returned before reaching its saved step") until a new node gets a Continue. Name this in the handoff.
- "A missing secret" should also say "no `outputs`".
- The handoff should also name `agents.md` line 266 (the `notStarted` fields) and line 284 ("Every run whose container started also has `outputs`").

## Questions

- Q1: put `notStarted` (`container`) in this change? My pick: yes.

## Not checked

No build or test run. I did not check Factory's use of `outputs`, or the contract snapshots.
