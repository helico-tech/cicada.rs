# Design

Factory wants one business work id, such as `jira:ABC-123`, on every message of a ticket's life. A send carries only
the correlation id and the headers its sender sets. Observers can add headers to a turn's sends, but each host would
write the same copying observer. Two ready-made actors also drop the correlation id. The owner agreed (F2,
2026-11-28); the picks are mine, under A1.

## Decisions

1. **`CopyHeaders` in `cicada::observer`.** `CopyHeaders::new(["work-id"])` is a `TurnObserver`. For each named
   header on the turn's message, it adds that header to every send of the turn, timers included (`Sends::All`).
   - It lives in the core, next to `TurnObserver`: no dependency, and it works on nodes and HTTP workers alike, as
     every observer does. Not taken: `cicada-actors` (it is no actor) or `cicada-otel` (it is no telemetry).
   - The existing rules hold. A send that sets the header itself keeps its own value. A header the limits refuse is
     left out with a warning. A message without the header adds nothing.
   - A host adds it with `ActorSystemBuilder::observe` or the `App`'s observer hook, like any observer.
   - `CopyHeaders::new` checks each name with the message limits' header check and returns an error naming a bad
     one, so a typo fails at startup instead of warning on every turn.
2. **The scheduler keeps the correlation id.** Its `Tick` (timer), its `Run` (self-send) and the send of the stored
   message to the target each carry the correlation id of the turn that sends them. The chain is armed by `Start`, or
   by an `Update` that carries a schedule; then each `Tick` arms the next `Tick` and a `Run`, and the `Run` sends to
   the target. So the runs carry the correlation id of the message that last armed the chain. An `Update` without a
   schedule does not re-arm and changes nothing here. A manual `Run` carries its own message's id.
   - With `CopyHeaders`, the same chain keeps the copied headers, because every link is a send of the previous turn.
   - No state field is needed, so the contract does not change.
   - Not taken: saving the arming message's id and headers in the state. That is a contract change, and the chain
     already carries them.
3. **The container actor keeps the correlation id** on all its sends. Its polls already do. Its outcome to the
   requester and its progress messages now carry the turn's correlation id too. That id comes through the polls from
   the message that last armed the poll: `Start`, or a later `Stop`, `Remove`, `Check` or repeated `Start`. Not taken:
   keeping the starter's id in the state, which changes the actor's contract. A caller that needs the starter's id
   keeps the same correlation id on its later messages to the job.
4. **Fan-in actors: the work id belongs in the payload.** An actor that sends in a turn caused by another work item
   (permits, placement, batcher, debouncer, a scheduler shared by several items) passes on that item's correlation id
   and headers. A copied header then names the wrong item, and no rule in the library can fix that. The debouncer is
   an example: a flush carries the last submission's correlation id, but the headers of the submission that armed the
   flush timer. The docs say so, and say to put the work id in the payload or the actor key for these. This is
   documentation only; nothing changes in those actors.
   - Watch notifications (`Failed`, `Stopped`) are written by the store: they keep the correlation id but no headers,
     so a watcher loses a copied header. Out of scope; the docs say so.
5. **No ADR.** No guarantee or wire format changes. A message that had no correlation id now may have one, which is
   additive. CHANGELOG: Added (`CopyHeaders`) and Changed (scheduler and container actor correlation).
6. **Tests** run on virtual time:
   - `CopyHeaders` copies a named header to a send and to a timer, leaves a send's own value, ignores names that are
     absent, and works on an HTTP worker (the existing worker parity harness).
   - A schedule started with correlation id `c1` delivers its runs with `c1`, and with `CopyHeaders` its `work-id`
     too; an `Update` with a schedule and `c2` makes later runs carry `c2`.
   - A container job started with `c1` sends its outcome and progress with `c1`; after a `Stop` with `c2`, the
     outcome carries `c2`.
   - `CopyHeaders::new` refuses a name with a NUL.

## Docs this breaks

No check breaks: the items are new. Two sentences become wrong, so the handoff names them:
- `docs/guide/actors.md` around line 200: the scheduler does not forward correlation ids;
- around line 235: the rate limiter keeps no headers, which `CopyHeaders` changes, because the rate limiter sends in
  the submitter's own turn.

It also asks for:
- the core guide's observer section (`CopyHeaders`);
- the design guide (where a work id belongs, fan-in actors, watch notifications);
- the actors guide's notes on correlation (scheduler, container actor).
