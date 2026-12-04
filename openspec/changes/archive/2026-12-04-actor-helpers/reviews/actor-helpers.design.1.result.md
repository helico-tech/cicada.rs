Verdict: not yet

## Blocking

1. **`outcome` does not compile as designed** (design.md, decision 4). It needs `O: Clone`, and `send_outcome` must use it. But `send_outcome` is generic over any `F: Flow`, and `Flow::Output` has no `Clone` bound (flow.rs:93). So this needs a new `Clone` bound on `Flow::Output`, which breaks hosts, and the design does not name that break. Fix: return `Option<FlowOutcome<&O>>`. It needs no `Clone`, and it still serializes for `send_outcome`.
2. **`Scheduler::ensure` cannot turn retry off** (decision 5, specs/scheduler). In `Update`, `retry: None` means "keep the old policy" (scheduler.rs `update`). So a state with `retry: None` leaves the old policy in place. That breaks "update it to `state`". Decide to map `None` to a one-attempt policy (the docs of `Update` say that turns retries off). Add a scenario for it.
3. **`start_in` is not decided** (decision 2). `Turn::create` returns `()`, so a turn cannot report "whether the run was created". Also not settled: is the create independent (`Turn::create`) or a child (`create_child`)? Pick the return type (I would take `Result<MessageId, TurnError>`) and pick independent.

## Notes

- A repeated `start` does not "replay" a running run. The host `Continue` cancels the armed one and arms a fresh one, which restarts the retry count. If a host calls `start` in `on_start` while it is in a crash loop, the retry count restarts on every boot. Say this in the rustdoc.
- `FlowRun::start` sends `Continue`, but `FlowMsg::start` builds `Start` with a reply route. Two `start`s with different meanings. Document the difference at least.
- `ensure` takes a full `SchedulerState`, which includes `armed_tick`, `runs` and `next_run`. Say that the state should come from `SchedulerState::new`.
- The proposal calls dead letters "the singleton". `DeadLetters` can have any name; `ensure` works on `&self`.
- `Cleanup::failure` would fit better in `flow-cancellation` or `flow-finalizer` than in `flows`.

## Questions for the owner

None.

## Not checked

I built and ran nothing. I did not check whether a late tick still delivers before an `ensure`'s `Update`/`Start` after downtime (mailbox order). I did not check the HTTP `ActorApi` path for `start`/`ensure`.
