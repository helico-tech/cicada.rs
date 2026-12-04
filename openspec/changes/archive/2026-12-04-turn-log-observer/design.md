# Design

Two additive items in `cicada`, from the Factory investigation (2026-12-04): a ready turn-log observer and a test
helper. The owner chose them (H3, H4); the shapes are my picks, following Factory's `turns.rs`, which the
investigation found generic.

## Decisions

1. **`pub struct TurnLog;`** in `cicada::observer`, with `TurnLog` as a unit value (`.observe(TurnLog)`), deriving
   `Debug`, `Clone`, `Copy`, `Default`. Target `cicada::turns`, so `RUST_LOG=info,cicada::turns=debug` sets its level
   alone and `cicada::turns=off` drops it.
2. **Lines**, each with `actor`, `msg` (type) and `id`:
   - `debug` `turn started` with `from` (an actor, `store` for a watch notification, `outside`) and `attempt`;
   - `info` `turn done` with `from`, `took` (milliseconds, from `tokio::time::Instant`, so tests stay on virtual
     time) and `sent` (a count); `turn failed, retried: <error>` with `retry`, the time of the next delivery;
     `turn cancelled`;
   - `warn` `turn failed: <error>` with `from` and `took`;
   - `debug` `turn ended without a commit (lease lost, node stopping, actor deleted or the commit did not get
     through)` when the observed turn is dropped without `turn_ended`. Not `warn`: every normal stop drops the turns
     still running, and the executor already logs a lost or abandoned turn with its reason;
   - `debug` `sent` for each send of the turn, with `to`, `sent_msg` and `sent_id` for the sent message, next to the
     turn's `actor`, `msg` and `id`. An observer sees sends only in `TurnEnd::sent()`, after the commit, so these
     lines come after the turn's end line, and a turn without a commit logs none.
   No payload or state is logged; an error is logged as the turn committed it.
3. **The span**: `turn.set_span(error_span!(target: "cicada::turns", "turn", actor, msg))`. An `error_span`, so a
   filter at `warn` keeps the fields on warnings; its target is the observer's, so turning the target off drops it.
   A turn keeps the last span an observer sets: a host with a span observer of its own (the `WorkSpan` example) adds
   it after `TurnLog` so its span wins, and the handoff says so.
4. **Not on by default** in `App`: a host adds `.observe(TurnLog)`. Factory's version moves here; its own copy can go.
   Not taken: `App::log_turns()` (one more method for `.observe(TurnLog)`).
5. **`TestActorsBuilder::register::<A: Actor>(self) -> Self`**: registers `contract_of::<A>()` on the test node,
   without hosting `A`, so a test can create or watch actors that another node hosts. It is registered in the step and
   order where the hosted types' contracts are registered. Every failure (a contract that does not build, a `Conflict`
   with another contract of that name, `InvalidContract`) is a `StartError` of `build` that names the type, as a
   hosted type's failure is. Not taken: a panic (the same fault would fail two ways); `register_contract(contract)`
   only (the typed form is what the four call sites need).

## Tests

`observer.rs` tests with a captured subscriber (`with_default`, no global state): a done, a failed, a retried and a
cancelled turn give their lines at their levels with the fields above and without the payload; a dropped turn gives
the `debug` line; a send gives its `debug` line with `sent_msg` and `sent_id`; `took` is measured on virtual time; a
handler's own line carries the span's `actor` and `msg`. In the testing harness: `register::<A>()` lets a test create
an `A` without hosting it; a conflicting contract of the same name is a `StartError` naming the type.

## Review

Design review 1: not yet. Taken: `register` fails as a `StartError` naming the type, in the hosted types' step; the
sent line's own field names; sends logged after the commit; `took` on tokio's clock; `retry` is the next delivery
time; scenarios for retried and cancelled turns; the span order in the handoff. The reviewer's question (a warning per
running turn at each stop): the lost-turn line is `debug`, as the executor logs that case with its reason. Kept as one
change (owner chose both; small).

## Docs this breaks

None. The handoff asks the core guide's observer section for `TurnLog` (its lines, levels and target, and
`.observe(TurnLog)`), and the testing section for `register::<A>()`.
