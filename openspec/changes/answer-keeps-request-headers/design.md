# Design

`CopyHeaders` (0.27.0) copies chosen headers of a turn's message, such as `work-id`, to every send of the turn, unless
the send sets that header itself. A ready-made actor that answers a request in a later turn stamps the headers of
whatever message triggered that turn. A survey of the twelve actors (2026-11-29) found:

- **Wrong today:** permits (a grant or an audit `Check` sent in another session's `Release`, `Cancel`, `Resize` or a
  `Failed` turn), placement (a grant sent after any `Release`, `Offer`, `Undrain` …, and `Gone` answers from an
  operator's turn), job graph (`JobStart` of job B sent in job A's `Result` turn, and the `JobGraphEnd` report sent in
  the last worker's or an operator's turn). Their answers also take the correlation id of the turn's message (inline,
  as `scheduler::correlated` does), not the request's.
- **Right already:** topic (deliveries go out from the publisher's turn), rate limiter and event (sent in the
  request's turn), debouncer (the flush timer is re-armed by the last `Submit`, the one it forwards; it already stores
  that correlation id), heartbeat watch and node down (no requester).
- **Not fixable here:** batcher (one batch holds many adders' items), dead letters (`Failed` carries no headers),
  supervisor (restarts run in `Failed` turns).

The owner's standing autonomy for Factory's line (A1) covers these picks.

## Decisions

1. **Store the request's headers and correlation id with the waiter; put them on the actor's own step message.**
   Permits: `WaitingRequest` and `PermitHolder`. Placement: `PlacementAsk` and `PlacementHolder`. Job graph:
   `JobGraphState`, filled by a `Start` while both fields are empty, so a repeated `Start` keeps them; a create may set
   them itself (they are public), and `check()` refuses stored headers that break the bound below or the core's header
   rules. A repeated `Acquire` or `Ask` of the same request keeps the first one's headers. Each gets `headers: BTreeMap<String, String>` and `correlation_id: Option<String>`, taken
   from `turn.message()` when the request arrives and carried from waiter to holder. The actors already answer through a
   message to themselves (`Notify`, `TellGone`, `Dispatch`, `Report`, `SendCancel`): that self-send gets the stored
   headers as its own headers and the stored correlation id. In its turn, `CopyHeaders` carries the headers on to the
   answer the normal way, and the existing inline copy of `turn.message().correlation_id` gives the answer the right
   correlation id. Nothing goes into a payload, so no message contract changes (design review 1). `JobCancel` and every
   `JobStart` of a run carry the run's headers that way too. One exception: anyone may send the job graph a `Report`,
   and `report()` sends `JobGraphEnd` in that sender's turn; that send gets the run's stored headers and correlation id
   directly (design review 2).
2. **The request's headers except trace context, within a bound.** The actor cannot know which headers matter;
   `CopyHeaders` chose them when the request was sent, so all are kept, except `traceparent`, `tracestate`, `baggage`
   and names starting with `cicada-link-` (the telemetry's timer links).
   Those belong to the turn that sends: `cicada-otel` sets them on the self-send, so the answer's trace continues from
   the turn that caused it, as `docs/architecture.md` (Telemetry) says (design review 1). The bound: headers are taken
   in name order, and one is kept when the UTF-8 bytes of all kept names and values stay within 1,024; one that does not
   fit is skipped with a `warn` log line naming it (never its value), and the next is tried. With the pools' limit
   of 2,000 waiters and holders that is at most about 2 MB of state. Not taken: a list of header names in each actor's
   settings (a second place to configure what `CopyHeaders` already says).

   **Known limit:** a request without a header (no `work-id`) stores none, so `CopyHeaders` still copies the triggering
   turn's value onto the answer; a send cannot opt out of an observer's header. Spec and docs say so: set the work id
   on every message of a piece of work (`CopyHeaders` on every node does that). **Second limit:** a host that gives
   `ActorTelemetry::with_propagator` another trace format (B3, Jaeger) has its trace headers stored and set on the
   self-send; the answer then continues the request's trace. Docs say so (design review 2).
3. **BREAKING: the three actors' contracts change, and five structs gain public fields.** `WaitingRequest`,
   `PermitHolder`, `PlacementAsk`, `PlacementHolder` and `JobGraphState` have only public fields, so a host's struct
   literal of one breaks; the CHANGELOG's BREAKING line names that too. The state schemas of `cicada.permits`, `cicada.placement` and
   `cicada.job-graph` gain the two fields (serde default, skipped when empty, so old state decodes). A node requires
   exact contract equality (docs/operations.md, "Changing a contract"), so this needs a maintenance window or new type
   names, as with 0.21.0's container contracts. The version is the next minor. **Release 0.27.1 before this lands**,
   so its additive changes do not wait for a breaking batch. The upgrade guide gets a 0.28.0 step (docs handoff).
4. **Out of scope:** batcher, dead letters and supervisor, for the reasons above, and the debouncer's manual `Flush`
   from an operator, which forwards with the operator's headers. Their docs, and the `CopyHeaders`
   doc (`observer.rs`, which today names batch, debounce and permit actors), say which actors keep the request's
   headers and which cannot. This touches `cicada` (`observer.rs`), so the `Crates:` line names it, and the change is
   not built next to `turn-span-headers` (design review 2).
5. **No ADR.** No guarantee changes. The contract change is covered by the existing procedure, and the CHANGELOG has
   a **BREAKING** line.

## Tests

Per actor, with `TestActors` on virtual time and `CopyHeaders::new(["work-id"])` on the node:
- Permits: session A holds the only permit, session B waits with `work-id=b`. A's `Release` (`work-id=a`) grants B, and
  B's `PermitNotice::Granted` carries `work-id=b` and B's correlation id.
- Placement: the same with `Ask` and a `Release`; a `Gone` from an operator reaches each holder with its own headers.
- Placement's `Gone` holders are removed before `TellGone` runs; each still gets its own headers.
- Job graph: a run started with `work-id=r`. Job B's `JobStart`, sent in job A's `Result` turn, carries `work-id=r`, and
  so does the `JobGraphEnd`, also when an outside `Report` triggers it.
- Old state without the fields decodes; its answers then carry the triggering turn's headers, as before.
- A request with `traceparent` and `work-id`: the answer carries the stored `work-id` and the trace context of the turn
  that sent it, not the stored one. A header past 1,024 bytes is skipped with a log line, and a smaller one after it is
  kept. `check()` refuses created state with a stored header that breaks the rules.

## Docs this breaks

The contract references in `docs/reference/contracts/` (regenerated with `CICADA_UPDATE_CONTRACTS=true`, part of the
change). The docs handoff asks for: the upgrade guide's 0.28.0 step (the three contracts change: a maintenance window
or new type names); in the actors guide's part on work ids, which actors keep the request's headers and which cannot,
and the known limit; the work-id paragraph of `docs/guide/design.md` (it names the permit pool and placement as actors
where the id must go in the payload) and `docs/guide/core.md` near line 435.
