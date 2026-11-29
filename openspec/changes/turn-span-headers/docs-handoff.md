# Docs handoff for turn-span-headers

Version: 0.27.1, released together with `container-secret-files` and the other changes of that batch. Refresh the
dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `cicada::observer::TurnStart::set_span(span: tracing::Span)`: a turn observer sets the `tracing` span the turn's
  handler runs in. Nodes and HTTP workers (they share the executor) run the handler's future inside it, so every
  `tracing` event of the handler, and of the code it awaits, is inside that span. A host builds the span from the
  message, such as `work_id` from the `work-id` header, so every log line of the turn carries
  `work_id=jira:ABC-123`.
- One span per turn. A later `set_span` replaces an earlier one, also one set by another observer: observers run in
  the order they were added, so the last one that sets a span wins. A `turn_started` that panics sets none: its span
  is dropped, and an earlier observer's span stays.
- Only the handler runs in the span. Loading the state, the effect checks and the commit run outside it, and the span
  is dropped when the handler returns or times out (so a tool that times spans does not count the commit). A turn
  without a span set runs as before, in no span made by the node; nothing is created then. A span set at a claim-limit
  start is never entered: no handler runs.
- No ready-made observer: `tracing` fixes field names at compile time, so a list of header names chosen at run time
  could only become one string field. Five lines of host code give the asked field name.
- `tracing::Span` (tracing 0.1) is now part of the public API of `cicada`.

Proof: `crates/cicada/src/tests/runtime/observer.rs`, section `the span of a turn's handler` (a work id on the
handler's lines before and after an await, the span closed before the observers are told the end; two observers; no
span; a panicking observer; a timeout ends the span); the same scenarios on a node and on a worker in
`crates/cicada/src/tests/runtime/worker_parity.rs` (`a_worker_runs_the_handler_in_the_span_an_observer_set` and the
three after it); unit tests in `crates/cicada/src/observer.rs`. The rustdoc of `TurnStart::set_span` has the observer
below as a doctest.

## 1. A span for the turn's log lines, in the observer section

**Where.** `docs/guide/core.md`, `Observers`, after the paragraph `**Copy headers.**`, as a paragraph
`**A span per turn.**`.

**Text.** To put a business work id on every log line of a turn, not only on its sends, an observer sets the `tracing`
span the handler runs in with `TurnStart::set_span` (from 0.27.1). The node, and an HTTP worker alike, runs the
handler's future inside it, so every `tracing` line of the handler and of the code it awaits carries the span's
fields. Pair it with `CopyHeaders`, which carries the header on to the sends:

```rust
use cicada::observer::{ObservedTurn, TurnObserver, TurnStart};

/// Puts the `work-id` header of each turn's message on the handler's log lines: `work_id=jira:ABC-123`.
struct WorkSpan;

impl TurnObserver for WorkSpan {
    fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
        let work = turn.message().headers.get("work-id").map(String::as_str).unwrap_or("");
        turn.set_span(tracing::info_span!("turn", work_id = %work));
        Box::new(())
    }
}
```

The block is the doctest of `TurnStart::set_span` in `crates/cicada/src/observer.rs`; no file of `examples/` has it.
A guide doctest of it needs `tracing` as a dependency of `cicada-examples` (check its `Cargo.toml`), or the block can
say "see the rustdoc" instead.

A turn has one span: the last observer that sets one wins, so build one span with all the fields you want. Only the
handler runs in it: loading, the checks of its effects and the commit do not, and the span ends when the handler
returns or times out.

**Caveats.** A span the log filter disables takes its fields off every line inside it, warnings included: an
`info_span!` under `RUST_LOG=warn` gives warnings without `work_id`. Make the span at the level of the lowest line that
needs its fields, or use `error_span!`. Spans from `turn_started` have no parent, so two observers' spans do not nest.
`cicada-otel` builds its spans with the OpenTelemetry SDK, not `tracing`, and is not affected.

## 2. A pointer in the logging part of operations

**Where.** `docs/operations.md`, `Logs`, after `Install a tracing subscriber in embedded hosts. App does this and
accepts RUST_LOG.`

**Text.** To put a work id or another field of the message on every log line of a handler, add an observer that sets
the turn's span (link: `guide/core.md#observers`). Mind the filter: a span below the `RUST_LOG` level
is disabled, and its fields are then on no line.

## Blocking

None. No doctest, link, guarantee row or skill route breaks: the items are new prose.

## Status

Ran: `cargo test -p cicada-examples --test docs` (11 passed); `cargo test --workspace` with PostgreSQL (3864
passed, 0 failed). Both items are proposed text; no protected
prose is written.
