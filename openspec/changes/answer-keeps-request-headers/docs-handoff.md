# Docs handoff for answer-keeps-request-headers

Version: 0.28.0 (**BREAKING**), released together with `topic-delivery-retry`. Refresh the dependency pins of
`docs/how-to/install.md` once it is published.

## What changed

- The permit pool, the placement pool and the job graph keep the headers of the request they answer in a later turn.
  `WaitingRequest`, `PermitHolder`, `PlacementAsk`, `PlacementHolder` and `JobGraphState` gain
  `headers: BTreeMap<String, String>` and `correlation_id: Option<String>`: the headers and correlation id of the
  `Acquire`, the `Ask`, or the run's first `Start` that carried any. A repeated `Acquire`, `Ask` or `Start` keeps the
  first one's. A create of a job graph run may set them itself.
- What is kept: every header except trace context (`traceparent`, `tracestate`, `baggage`, names starting with
  `cicada-link-`, in any case), taken in name order while the UTF-8 bytes of the kept names and values stay within
  1,024. A header that does not fit is skipped with a `warn` log line that names it (never its value), and the next one
  is tried.
- How it reaches the answer: the actor already answers through a message to itself (`Notify` and `TellGone` of the
  pools; `Dispatch`, `SendCancel` and `Report` of a run). That step message now carries the stored headers and
  correlation id, so in its turn `CopyHeaders` carries the headers on to the `PermitNotice`, the `PlacementAnswer`
  (`gone` included), the `JobStart`, the `JobCancel` and the `JobGraphEnd`. A `Report` that another actor sends makes
  the run send its `JobGraphEnd` with the stored headers and correlation id directly.
- These answers now carry the correlation id of the request, not that of the turn that sends them (before, a grant
  sent in another session's `Release` carried the `Release`'s correlation id).
- Known limit: a request without the header stores none, so `CopyHeaders` still copies that header of the turn that
  sends the answer. Set the work id on every message of a piece of work (`CopyHeaders` on every node does that).
- Second limit: a host that gives `ActorTelemetry::with_propagator` another trace format (B3, Jaeger) has those trace
  headers stored and set on the step message, so the answer continues the request's trace instead of the turn that
  caused it. With the default W3C propagator, the telemetry sets the trace context of the turn that sends the step
  message.
- Not covered: the batcher (one batch, many adders), the dead letters and the supervisor's restarts (a `Failed` has no
  headers), and a debouncer's manual `Flush` (it forwards with its sender's headers; a scheduled flush has those of
  the last `Submit`). Topic, rate limiter, event, debouncer flushes, heartbeat watch and node down were right already.
- The state contracts of `cicada.permits`, `cicada.placement` and `cicada.job-graph` change (two optional fields, left
  out when empty, so stored state decodes), so their contract hashes change. Decoding refuses stored headers with trace
  context, past 1,024 bytes, or out of a message's header and correlation id limits.

Proof: `crates/cicada-actors/tests/permits.rs` (section "A grant carries the headers of its request"),
`crates/cicada-actors/tests/placement.rs` (section "A placement answer carries the headers of its ask"),
`crates/cicada-actors/tests/job_graph.rs` (section "A run's sends carry the headers of the Start that began it"), and
the unit tests of `crates/cicada-actors/src/headers.rs`. The rustdoc of `CopyHeaders` (`crates/cicada/src/observer.rs`)
and of `PermitsActor`, `PlacementActor`, `JobGraphState`, `BatcherActor`, `DebouncerActor`, `DeadLettersActor` and
`SupervisorActor` says which actors keep a request's headers. No worked example changes.

## 1. Upgrade step for 0.28.0

**Where.** `docs/how-to/upgrading.md`, a new `## Upgrade to 0.28.0` above `Upgrade to 0.27.0`, shared with
`topic-delivery-retry`'s step.

**Text.** Version 0.28.0 changes the contracts of `cicada.permits`, `cicada.placement` and `cicada.job-graph` (and
`cicada.topic`, see that change's handoff). Their type names are fixed, so hosts use a maintenance window, as for
0.25.0's placement pool: stop every host of the type, delete its actors and then its registration, start the new hosts
and create the actors again. In Rust, add `headers: BTreeMap::new()` and `correlation_id: None` to struct literals of
`WaitingRequest`, `PermitHolder`, `PlacementAsk`, `PlacementHolder` and `JobGraphState` (or build a run with
`JobGraphState::new`).
Answers of these actors now carry the correlation id of the request they answer: a host that matched a grant to the
`Release` that freed it by correlation id must match by request id instead.

**Caveats.** One window covers all four types; do not upgrade them one by one.

## 2. Which actors keep the request's headers

**Where.** `docs/guide/actors.md`, `Shared conventions`, after the paragraph that starts `Forwarded deliveries get new
ids`.

**Text.** With a `CopyHeaders` observer on the node, an answer sent in the request's own turn carries the request's
headers anyway. The permit pool, the placement pool and the job graph also answer in later turns, caused by another
caller's message (a grant in another session's `Release`, a `gone` from an operator, job B's `JobStart` in job A's
`Result`). From 0.28.0 they keep the headers of the request (except trace context, at most 1 KiB, a skipped header is
logged by name) and its correlation id, and put them on their own step message, so the answer carries the requester's
work id. The batcher, the dead letters, the supervisor and a debouncer's manual `Flush` cannot: put the work id in the
payload there.

**Caveats.** A request without the header stores none, and its answer then gets the value of the turn that answers it:
set the work id on every message of a piece of work. A propagator other than W3C has its trace headers stored, so
those answers continue the request's trace.

## 3. The work-id paragraph of the design guide

**Where.** `docs/guide/design.md`, the paragraph that starts `A business work id that names a piece of work` (under
`Design protocols`).

**Text.** Replace the list of fan-in actors: the permit pool, placement and the job graph now keep the request's headers
and correlation id and answer with them (from 0.28.0); the batcher, the debouncer's manual flush, and a scheduler
shared by several items still pass on the headers of the turn's message, so put the work id in the payload or the actor
key there. The debouncer's scheduled flush carries the correlation id and headers of the last submission, which armed
its timer (the current sentence, "the headers of the submission that armed its timer", stays true: every `Submit`
re-arms it).

## 4. The Copy headers paragraph of the core guide

**Where.** `docs/guide/core.md`, `Observers`, the paragraph `**Copy headers.**`, its last sentence (`For actors that
send on behalf of several items, ...`).

**Text.** Add before it: the permit pool, the placement pool and the job graph keep the headers of the request they
answer in a later turn (from 0.28.0), so their answers carry the requester's work id; a request without the header
gets the answering turn's value.

## Blocking

None. No doctest, link, guarantee row or skill route breaks: no guide block writes a literal of the five structs.

## Status

The four items are proposed text; no protected prose is written. Checks run: `cargo fmt --all --check`; `cargo clippy
-p cicada -p cicada-actors --all-targets --all-features -- -D warnings`; `CICADA_UPDATE_CONTRACTS=true
CICADA_UPDATE_OPENAPI=true cargo test --workspace` (3889 passed, 0 failed); `cargo test -p cicada --all-features` and
`cargo test -p cicada-actors --all-features` with PostgreSQL (2701 passed, 0 failed); `cargo test -p cicada-examples --test docs`
(11 passed); `openspec validate answer-keeps-request-headers --strict` (valid).
