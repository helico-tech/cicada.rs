# Docs handoff for work-id-header

Version: 0.27.0, released together with `flow-ends` and `flow-request-target`. Refresh the dependency pins of
`docs/how-to/install.md` once it is published.

## What changed

- `cicada::observer::CopyHeaders` is a ready-made `TurnObserver`. `CopyHeaders::new(["work-id"])` returns
  `Result<CopyHeaders, HeaderNameError>`; the observer copies each named header of the turn's message to every send of
  the turn, timers included (`Sends::All`). A host adds it like any observer: `ActorSystemBuilder::observe`,
  `Worker::builder(..).observe`, or the `App`'s `observe`. It runs on nodes and on workers over HTTP.
  - The ordinary observer rules hold: a send that sets the header itself keeps its own value; a message without the
    header adds nothing; a header the limits refuse is left out with a warning (the message limits make that rare, as
    the value already passed them on the incoming message).
  - `CopyHeaders::new` checks each name with the header-name limits (at most 200 characters, no NUL) and returns a
    `HeaderNameError` that names the bad one, so a typo fails at the start rather than warning on every turn.
  - A message sent from outside the actors (a client, `ActorSystem::send_with`) gets its header from its sender:
    `SendOptions::new().header("work-id", "jira:ABC-123")`. From then on the observer carries it.
- The scheduler's `Tick`, `Run` and delivery to the target carry the correlation id of the turn that sends them. The
  chain is armed by `Start` or by an `Update` with a schedule, so each delivery carries the correlation id of the
  message that last armed the chain. An `Update` without a schedule does not re-arm and changes nothing here. A client's
  `Run` carries its own correlation id. With `CopyHeaders`, the copied headers follow the same chain. Before, the
  deliveries had no correlation id. No contract changes.
- The container actor's end (`ContainerEnded`) and progress (`ContainerProgress`) messages carry the turn's correlation
  id, as its polls already did. That is the id of the message that last armed the poll: the `Start`, or a later `Stop`,
  `Remove`, `Check` or repeated `Start`. A `Start` on an ended job sends the saved end in its own turn, with its own id.
  No contract changes.

Proof: `crates/cicada-test/tests/copy_headers.rs` (a send, a timer and the timer's own send, a send's own value, an
absent name, a refused name); `a_worker_ends_every_turn_as_a_local_node_does` in
`crates/cicada/src/tests/runtime/worker_parity.rs` (a `work-id` copied by a worker as by a local node);
`the_runs_of_a_schedule_carry_the_correlation_id_and_copied_headers_of_the_message_that_armed_it` in
`crates/cicada-actors/tests/scheduler.rs`; `the_progress_and_the_end_carry_the_correlation_id_of_the_start` and
`after_a_stop_the_end_carries_the_correlation_id_of_the_stop` in `crates/cicada-containers/tests/actor.rs`. The rustdoc
of `CopyHeaders` has a small example.

## 1. `CopyHeaders` in the observer section

**Where.** `docs/guide/core.md`, `Observers`, after the paragraph on `add_header_for`; or a subsection
`Copy headers` before `OpenTelemetry`.

**Text.** To carry a business work id (for example `work-id: jira:ABC-123`) through every message of a piece of work,
add `.observe(CopyHeaders::new(["work-id"])?)`. It copies each named header of a turn's message to every send of the
turn, timers included, so the id follows replies, flows, timers and the ready-made actors that send in that work's own
turn. Set the header on the first message from outside with `SendOptions::new().header("work-id", ..)`. A send that sets
the header keeps its own value; `CopyHeaders::new` refuses a name with a NUL or of more than 200 characters. It works on
nodes and on HTTP workers alike. A Rust block can follow the rustdoc of `CopyHeaders` or
`crates/cicada-test/tests/copy_headers.rs`; no file of `examples/` has it.

**Caveats.** Only headers on the message of the turn are copied: a watch notification (`Failed`, `Stopped`) is written
by the store without headers, so a watcher's sends lose the header. See item 2 for fan-in actors.

## 2. Where a work id belongs

**Where.** `docs/guide/design.md`, `Design protocols`, after the paragraph `Keep three identities distinct`; or
`Coordinate work and time`.

**Text.** A business work id that names a piece of work across many actors and days can travel as a header with
`CopyHeaders` (core guide, `Observers`): every send of a turn gets it from the turn's message. That is right when each
turn works for the item whose message it handles. An actor that sends in a turn caused by another item passes on that
item's correlation id and headers, so a copied header then names the wrong item. That holds for the fan-in actors: the
permit pool, placement, the batcher, the debouncer, and a scheduler shared by several items. The debouncer, for
example, flushes with the last submission's correlation id but the headers of the submission that armed the flush
timer. For these, put the work id in the payload or in the actor key. Watch notifications carry no headers either.

**Caveats.** No library rule fixes the fan-in case; it is a design choice per protocol.

## 3. The scheduler forwards correlation ids

**Where.** `docs/guide/actors.md`, `Scheduler`, the sentence `Correlation ids are not forwarded.`

**Text.** Replace with: Each delivery carries the correlation id of the message that last armed the chain: `Start`, or
an `Update` with a schedule (an `Update` without one does not re-arm). A manual `Run` carries its own. With
`CopyHeaders` on the node, the copied headers follow the same chain.

**Caveats.** Before 0.27.0 the deliveries had no correlation id. A scheduler shared by several work items carries the
id of whichever message armed it last (item 2).

## 4. The rate limiter and copied headers

**Where.** `docs/guide/actors.md`, `Rate limiter`, the sentence `Forwarded messages keep the submission’s correlation id
but not its headers or retention.`

**Text.** Replace with: Forwarded messages keep the submission's correlation id, but not its retention, and no header of
it except those a `CopyHeaders` observer on the node copies (the forward is sent in the turn of the submission).

## 5. The container actor's correlation id

**Where.** `docs/guide/containers.md`, `The end` (the container actor's end and progress); the actors guide has no
container section.

**Text.** The end and the progress messages carry the correlation id of the message that last armed the actor's poll:
the `Start`, or a later `Stop`, `Remove`, `Check` or `Start`. A caller that needs the starter's id on the end gives its
later messages to the job the same correlation id. With `CopyHeaders`, copied headers follow the same way.

**Caveats.** Before 0.27.0 the end and the progress had no correlation id.

## Blocking

None. No doctest, link, guarantee row or skill route breaks: the items are new and the wrong sentences are prose only.

## Status

Ran: `cargo test -p cicada-examples --doc` (53 passed) and `--test docs` (11 passed). All five items are
proposed text; no protected prose is written.
