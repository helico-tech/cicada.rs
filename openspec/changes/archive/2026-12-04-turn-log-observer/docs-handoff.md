# Docs handoff for turn-log-observer

Version: 0.30.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

Two additive items in `cicada`; nothing breaks.

- `cicada::observer::TurnLog` (a unit struct: `.observe(TurnLog)`), an observer that logs every turn under the
  `tracing` target `cicada::turns`. Not on by default, in `App` neither. Every line has `actor`, `msg` (the message
  type) and `id` (the message id):
  - `debug` `turn started`, with `from` (the sending actor, `store` for a watch notification, `outside`) and `attempt`;
  - `info` `turn done`, with `from`, `took` (milliseconds) and `sent` (how many messages the turn sent);
  - `info` `turn failed, retried: <error>`, with `retry` (when the retry is due: `in PT5S` after the commit, or an
    instant);
  - `info` `turn cancelled`;
  - `warn` `turn failed: <error>`, with `from` and `took`;
  - `debug` `turn ended without a commit (lease lost, node stopping, actor deleted or the commit did not get
    through)`;
  - `debug` `sent`, one per send of the turn, with `to`, `sent_msg` and `sent_id`. These come after the end line,
    because an observer sees the sends only after the commit; a turn without a commit logs none.

  No payload or state is logged. Each handler runs in the span `turn{actor msg}`, an `error_span` under the target
  `cicada::turns`, so a filter at `warn` keeps its fields on warnings and `cicada::turns=off` drops the lines and the
  span. `took` uses tokio's clock (virtual time in a paused test). Proved by the `the_turn_log_*` tests and
  `a_span_observer_added_after_the_turn_log_wins` in `crates/cicada/src/tests/runtime/observer.rs`, and
  `the_span_of_the_turn_log_is_an_error_span_under_its_target_with_the_actor_and_the_message_type` in
  `crates/cicada/src/observer.rs`. The rustdoc of `TurnLog` holds the table of lines and a compiled example.
- `TestActorsBuilder::register::<A>()` (also through `cicada_test::TestActors`): registers the contract of `A` on the
  test node without hosting it, so a test can create, send to and watch actors that another node hosts. No turn of `A`
  runs on the test node. `build` registers it after the hosted types, in call order; a contract that does not build,
  that the store refuses, or that conflicts with another contract of its name fails `build` with a `StartError` that
  names `A` (a `StartProblem::ContractConflict` with `actor` = the Rust type name for a conflict). Proved by
  `a_test_node_registers_a_type_it_does_not_host_and_runs_no_turn_of_it` and
  `a_registered_type_whose_contract_conflicts_fails_build_with_a_start_error_naming_it` in
  `crates/cicada/tests/registration.rs`.

## 1. A log line per turn

**Where.** `docs/guide/core.md`, `Observers`: a paragraph after `A span per turn`, such as **A log line per turn.**
**Text.** For a log line per turn, add `.observe(TurnLog)` (`cicada::observer::TurnLog`, from 0.30.1). It logs under
the target `cicada::turns`: `info` when a turn is done (with `took` in milliseconds and `sent`), retried (with `retry`)
or cancelled, `warn` when it failed, and `debug` when it starts, for each send and when it ended without a commit.
Every line carries `actor`, `msg` and `id`; no payload or state is logged. Set its level alone with
`RUST_LOG=info,cicada::turns=debug`, or turn it off with `cicada::turns=off`. It also runs each handler in the span
`turn{actor msg}`, an `error_span`, so the handler's own lines carry the actor and the message type. A host with a span
observer of its own (the work-id span above) adds that observer after `TurnLog`, so that its span wins: a turn keeps
the last span set. The full list of lines and fields is in the rustdoc of `TurnLog`.
**Caveats.** Not on by default, in `App` neither: the host adds it with `observe`. `sent` lines come after the end
line, and only for a committed turn. A turn that ends without a commit is a `debug` line, not a warning: every normal
stop drops the turns still running, and the node already logs a lost turn with its reason. Its span replaces an
earlier observer's span (order matters).

## 2. Register a type a test does not host

**Where.** `docs/guide/core.md`, `Testing with TestActors`: a sentence after the paragraph that starts
`advance_time_by(duration)`.
**Text.** To create, send to or watch actors of a type that another node hosts, register its contract without hosting
it: `TestActors::builder().register::<OrderActor>()` (from 0.30.1). No turn of that type runs on the test node, so its
messages stay pending. A conflicting contract of the same name fails `build` with a `StartError` that names the type.
**Caveats.** The type is registered after the hosted types; to run its turns, host it (or a `Probe` of its ref)
instead.

## Blocking

None.

## Status

Checks run on this branch: `cargo test -p cicada --lib observer` (60 passed), `cargo test -p cicada --features testing
--test registration` (14 passed), `cargo test -p cicada --all-features` with PostgreSQL (all suites pass, 1,700 lib
tests), `cargo test -p cicada-examples --test docs` (11 passed), `--test skill` (18 passed) and `--doc` (59 passed).
Both sections above are proposed text; no prose is written yet.
