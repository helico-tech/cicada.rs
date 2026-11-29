Verdict: not yet

## Blocking

1. Container chain claim contradicts the code. Where: design.md decision 3 and specs/container-actor ("so they carry the correlation id of the message that started the job"). Why: `arm()` in crates/cicada-containers/src/actor/mod.rs copies the current turn's correlation id. `Stop`, `Remove`, `Check` and a repeated `Start` all re-arm the poll, so later polls, progress and the outcome carry the id of the last message that re-armed it, not the starter's. Fix: say "the last message that armed the poll", add a scenario (Start c1, Stop c2: outcome carries c2). Or decide to keep the starter's id, but that needs a state field, which is a contract change.
2. Scheduler: there is no `Set` message, and "the message that set it" can be read two ways. Where: decision 2 and specs/scheduler. Why: the state is set at create. The chain is armed by `Start` or by an `Update` that has a schedule. An `Update` with no schedule does not re-arm; a manual `Run` carries its own id. Fix: name the arming messages, say "the message that last armed the chain", and add a scenario for an `Update` that re-arms with c2.

## Notes

- "Docs this breaks: None" is wrong. docs/guide/actors.md:200 says the scheduler's "Correlation ids are not forwarded". actors.md:235 says the rate limiter keeps no headers, which `CopyHeaders` makes false (the rate limiter sends in the submit's own turn). Name both in the handoff.
- Watch notifications (`Failed`/`Stopped`) are written by the store: they keep the correlation id but no headers. So a watcher (supervisor, flow) loses the work id. Say so in the docs, or put it under Out of scope.
- Debouncer: its flush takes the correlation id of the last submission, but the copied header comes from the submission that armed the flush timer. The fan-in docs should state this mismatch.
- Decision 2: "target → next Tick" is wrong. The Tick turn arms the next Tick.
- `CopyHeaders::new` with an invalid name: refuse it at build time or let it never match? Decide this.

## Owner questions

None.

## Not checked

HTTP worker observer parity in code, the flow and reply-route header paths, whether a change to the `SchedulerMsg` rustdoc rewrites its contract description.
