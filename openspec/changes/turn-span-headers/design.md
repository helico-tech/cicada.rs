# Design

Factory wants its work id on every log line of a turn, as a `tracing` span field. Today a handler runs in no span, and
an observer sees only the synchronous `turn_started`, so it cannot wrap the handler's future. One executor runs the
turns of nodes and of HTTP workers (`runtime/executor.rs`, `Holder::Store` and `Holder::Source`), and both have
observers, so one change covers both. The owner's standing autonomy for Factory's line (A1) covers these picks.

## Decisions

1. **An observer hands the node a span; the node runs the handler in it.** `TurnStart::set_span(span: tracing::Span)`.
   The executor runs the handler's future (`(loaded.run)(..)`, inside the turn timeout) instrumented with that span,
   so every `tracing` event of the handler and of code it awaits is inside it. A host writes the span with the fields
   it wants:

   ```rust
   impl TurnObserver for WorkSpan {
       fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
           let work = turn.message().headers.get("work-id").map(String::as_str).unwrap_or("");
           turn.set_span(tracing::info_span!("turn", work_id = %work));
           Box::new(())
       }
   }
   ```

   Not taken: `NodeConfig::span_headers(["work-id"])` or a field on `CopyHeaders`, as Factory suggested. `tracing`
   needs field names fixed at compile time, so a list of header names chosen at run time can only become one string
   field (`headers="work-id=jira:ABC-123"`), not `work_id=jira:ABC-123`. The hook gives the asked line with five lines
   of host code, and lets a host pick the span's name, level and other fields.
2. **One span per turn.** A later `set_span` replaces an earlier one, also from another observer: observers run in
   the order they were added, so the last one that sets a span wins. Spans made in `turn_started` have no parent, so
   they cannot be nested into one chain (design review 1). The doc says: build one span with all your fields. A
   `turn_started` that panics sets no span, as it adds no headers: a span it set before the panic is dropped, and an
   earlier observer's span stays.
3. **Only the handler runs in it, and the span ends with it.** The executor drops its handle when the handler returns
   or times out, so a tool that times spans (such as `tracing-opentelemetry`) does not count the commit. Loading the
   state, the effect checks and the commit are the runtime's own work and
   keep their current logging. A turn without a span set runs as today; nothing is created then, so a node without
   such an observer pays nothing. A span set at a claim-limit start is never entered: no handler runs.
4. **No ready-made observer.** The guide shows the five lines above; a ready-made one would hit the field-name limit of
   decision 1. Not taken: a fixed span `cicada_turn` with `actor` and `message_id` on every turn. Nobody asked for it,
   and it would change the log output of every host.
5. **Public API on `tracing` 0.1.** `cicada` already depends on `tracing` 0.1 (workspace pin 0.1.44); `set_span` puts
   `tracing::Span` into the public API. `tracing` 0.1 has been stable for years, and a host that logs with it already
   has it. CHANGELOG: an Added line.
6. **No ADR, no wire change.** Observers have no say in a turn (the existing requirement): a span changes no outcome,
   send or commit. `cicada-otel` builds its spans with the OpenTelemetry SDK, not `tracing`, and does not change.

## Tests

A small recorder `Subscriber` written in the test (or `tracing-subscriber`, added as a dev-dependency of `cicada`)
records the span fields of each event, also for turns that run on spawned tasks. On a node with `TestActors` on virtual time, and on a worker in `tests/runtime/worker_parity.rs`: a handler's event carries
`work_id` from the message's header; with two observers setting spans, the last one's fields are present and the first
one's are not; a turn without a span set logs as today; an observer that sets a span and then panics leaves the
earlier observer's span.

## Docs this breaks

None. The docs handoff asks for a short part in the core guide's observability section: the five-line observer, one
span per turn, with `CopyHeaders` for the sends; that a span disabled by the log filter (an `info_span!` under
`RUST_LOG=warn`) takes its fields off every line, warnings included, so make it at the level of the lowest line that
needs them, or `error_span!`; and a pointer in the operations guide's logging part.
