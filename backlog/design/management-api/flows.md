# Flow runs and the ready-made actors

Five new routes, three changed ones, no schema migration. No ready-made actor gets a route.
Nothing here was built or run. Costs are estimates from the code, not measurements.

## What all of it rests on

### 1. The list needs no names: `FlowRuns` finds the flows itself

Today `Projection::sources` is a fixed list (`cicada-core/src/projection/mod.rs:122`). The runner turns it into a set
once (`projection/runner.rs:100`) and drops a hint of any other type (`runner.rs:449`). So a projection cannot find
flows today. It is a limit of the declaration, not of the store: `projection_lag` takes the types with every call
(`store/sqlite/store.rs:2530`, `store/postgres/store.rs:2554`).

The change:

- `Projection` gets `fn takes(&self, contract: &Contract) -> bool`, `false` by default. The sources are then the named
  ones plus every registered type it takes.
- `Work.types` becomes a value behind its mutex. Each scan reads `Store::list_types` first and sets it again.
- A hint of a type name the runner has not seen starts a scan at once. Without this the first run of a new flow would
  appear up to 60 s late (`SCAN_EVERY`, `runner.rs:39`), which is bad in `dev`. A type is registered before any actor
  of it exists, so that scan sees it.
- `FlowRuns::rows` never fails on a state it cannot decode: it logs a warning and returns no rows. Today a failing actor stays
  behind and keeps a version from completing (`runner.rs`, `scan`). A host could leave a bad type out by name; now one
  bad run, or an actor that only looks like a flow, would hold back the list for ever. Test: a store with one
  undecodable run still completes version 2.
- `FlowRuns` becomes a unit struct: `.project(FlowRuns)`. `of`, `flow`, `named` and `flow_named` go. The test for a flow
  is the one of `flow_run` (`cicada-actors/src/flow/routes.rs:266`): it takes `Continue`, and its state has `input` and
  `journal`. Move it to one function.
- `GET /projections` shows the sources found at the last scan (`api/mappings.rs:248`).
- `cicada-server` always declares it. `CICADA_FLOWS` goes (`cicada-server/src/main.rs:73`, `settings.rs`).

A Rust host still writes two lines, `.routes(flow_routes)` and `.project(FlowRuns)`. `flow_routes` gets the system, so it
logs a warning when the projection is not declared.

### 2. The row of `cicada.flow-runs`, version 2

New fields: `armed` (id of the message that runs the next turn), `retries`, `tries`, `notRetryable`, and `phase`
(`active` or `ended`), which is also a filter field next to `type` and `status`. `Projection::VERSION` goes from 1 to 2.
The rows are built again beside the old ones; reads serve version 1 until that is done. This is the normal way of
ADR 0102 and needs no step of an operator. New fields of the row have `#[serde(default)]`. Nodes of the old version stop writing rows once version 2 is complete.

**The flow routes read version 2 only**, also while it is being built, and say `complete: false` until it is. Version 1 holds
only the flows that a host named and has no `phase`, so its rows would hide runs and answer `complete: true`. This needs
a read of a given version in `RowsQuery`.

### 3. `stuck`: a run whose turn failed

A failed turn writes no state (`store/sqlite/store.rs:1702`), so the row and `GET /flows` still say `running`. But the
state holds `armed`. The rule:

- the run is `running` or `cancelling`, and
- `armed` is set, that message is not pending any more, and the mailbox holds no `Continue`, `Start` or `Cancel`, or
- `armed` is empty, there is no open wait, the journal is empty and no `Continue` or `Start` is in the mailbox
  (`never_began`, `routes.rs:290`): `notStarted`.

The message's outcome gives `reason`, `error` and `since`. When the outcome is past its retention the reason is
`unknown`: the run is still shown as stuck, only the error is lost. A run in a wait with a deadline whose timer was
purged counts too; a reply still moves it, its deadline does not.

The look at the mailbox matters after a retry: the state names the old message until the new `Continue` has had its turn,
which takes long while the actor is paused or no worker is up. Test: retry a stuck run whose mailbox is paused; `stuck` is
null.

A read can fall between two turns: `armed` is then done, and the state is old. So a run is called stuck only after its
actor was read again at the same version. On the list only the candidates are read again, which are few.

### 4. One new store read

`Backend::next_turns(&[(ActorAddress, Option<MessageId>)])` gives per run: paused or not, and of the message: pending,
`deliver_at`, `failures`, `last_error`. It also gives the actor's version, whether a valid lease holds the message
(`turnRunning`), the outcome of the message when it is not pending (status, error, time), and whether the mailbox holds a
`Continue`, `Start` or `Cancel`. That is a fixed number of statements for a page, by primary key and by `messages_mailbox`: `= ANY($1)` on
PostgreSQL, `IN (SELECT value FROM json_each(?))` on SQLite. No index, no migration. `Store::status` per id would do
for one run, but not for a page of 100. The in-memory test store and the conformance suite get it too.

### 5. `read_rows` gets a prefix and labels

`Backend::read_rows` (`sqlite/store.rs:2628`, `postgres/store.rs:2653`) gets two conditions:

- the prefix of `source`, in the form that `list_actors` has (`sqlite/store.rs:875`). When the prefix has a `/`, the
  route also passes the filter `type`, which PostgreSQL answers from `projection_rows_filters`;
- labels, as `EXISTS (SELECT 1 FROM actors WHERE address = source AND labels ...)`: a lookup by primary key. Labels are
  fixed for the life of an actor, so this cannot disagree with the row.

Both are general. `GET /projections/{name}` can take `prefix` and `label` later for nothing.

## The operations

### `GET /flows` (new, read)

For: the table of runs in a UI, `cicada get runs`, and "what is broken now".

- How: `DeclaredProjection::rows` for `cicada.flow-runs`, then `next_turns` once for every run of the page, with a
  message id only for the active ones, as `paused` is needed of ended runs too. The candidates for `stuck` are read again in
  one call by their addresses.
- `prefix`, `label` and `status` are conditions in SQL. `stuck` adds `phase=active` in SQL and tests the rest in code.
  `endedSince` is tested in code, as the row's order is its start. A request reads at most 1000 rows, so with these two
  a page can be short or empty while `next` is not null. The document says so.
- `type` and `status` repeat, so `read_rows` takes a set of values per filter field. `startedSince` and `startedUntil` are a
  range on `ord`, which is the start, and use the order index.
- `parent` is a condition like that of the labels: `EXISTS (SELECT 1 FROM actors WHERE address = source AND parent = ...)`.
- Cost: a page is a fixed number of reads, about six. On SQLite a rare status walks the rows in order with `json_extract`; I
  expect tens of milliseconds at 100,000 rows. That is not measured.
- Fails: `404 no-such-projection` when this node does not declare `FlowRuns`, with the line to add in the detail.
  `400` for a wrong filter. `409 projection-version-changed` for a cursor from before a rebuild.
- Limits: a run appears a moment after its commit. `complete: false` while the first build runs.
- Live: `GET /projections/cicada.flow-runs/changes` exists and says when to read again. It says nothing when a run gets
  stuck, as a failed turn is no change of the actor. A UI polls for that.

### `GET /flows/stats` (new, read)

For: the numbers on the tabs. How: a new store read that counts `projection_rows` of one projection version, grouped by the
filter fields `type` and `status`, with the conditions of the list. No index and no migration. Cost: it reads every matching
row, so it grows with the number of runs that are kept; not measured. `stuck` is not counted, as it is not in the row.

### `GET /flows/types` (new, read or worker)

For: a "start a flow" form. How: `system.types()` and the test of point 1; the input's schema is
`state.properties.input` with the `$defs` of the state's schema. One read. No failure of its own. `/flows/...` with one
segment is free, as every run has two.

### `GET /flows/{type}/{key}` (changed, read or worker)

New on every answer: `labels`, `parent`, `paused`, `nextTurnAt`, `failures`, `lastError`, `stuck`. How: `view`
(`routes.rs:338`) gets the snapshot, which has the first three (`runtime/results.rs:121`), and `next_turns` for the one
run. One or two more reads, a third when it looks stuck. During a `wait` the poll reads only the actor as today; the
extra reads happen once, for the answer.

`include` adds what can be large:

- `input`: the input.
- `steps`: `FlowStepView` for each entry of `journal`, then of `cleanup` (`flow.rs:842`). Message ids become step ids in
  `waitsFor`. A request gets its status from the kept replies, and is `failed` when the reply is the failure of the run
  it asked (`is_failed_run`, `flow.rs:1448`). At most 2000 entries, no paging.
- `results`: those steps with their results, replies and signal values. As large as the state of the run.

It is a stable form of its own, so the journal can change without changing the API.

What it cannot show, and why:

- the step that runs now or is being tried again: its id is only known to the flow's code until it is saved;
- when a step began, or how long it took: only the end is saved;
- attempts of before a retry of the run: the retry cuts the journal.

### `PUT /flows/{type}/{key}` (changed, worker)

`labels` in the body. How: `CreateOptions::labels` in `start` (`routes.rs:180`), which now passes none. The checks exist.
A wrong label is a `400`. A run that exists keeps its labels, so a repeat stays safe.

### `POST /flows/{type}/{key}/retry` (changed, worker)

It now also takes a stuck run, which is a `409` today. How: when the run is stuck, `retry` (`routes.rs:248`) sends
`Continue` in place of `Retry`. When the armed message has a failed or cancelled outcome, it goes through the core's retry of
a message (`send_copy`), so the outcome gets `retriedBy` and leaves the open failures. Only when that outcome is purged or
past its retention, or the run never began, is it a fresh `Continue`. The engine already handles that: a public `Continue` cancels the armed one if it is
there and arms a new one (`flow.rs:4907`). `retries` stays the same. If the run moved on in between, the `Continue`
is harmless: no saved step runs twice. A run whose code no longer fits its journal gets stuck again; that is right.

### `POST /flows/{type}/{key}/signals` and `/cancel` (changed, worker)

Only a `403` in the document: with a scope `read` a known token can now be refused here. `support::secure`
(`cicada-axum/src/routes.rs:847`) writes it. No change of behaviour. If the merge adds the `403` everywhere, these two
can be dropped from the fragment.

### `POST /flows/bulk-cancel` and `POST /flows/bulk-retry` (new, operator)

For: 200 runs failed on a bug that is fixed now. `GET /flows` with the same filter shows them first.

- How: with a filter, walk the rows as the list does. With `runs`, no projection is needed. `bulk-cancel` sends `Cancel`
  to runs that are `running`. `bulk-retry` reads each run, applies `retry_refusal` or the rule of `stuck`, and sends
  `Retry` or `Continue`.
- A repeat is safe through the message id: a hash of the verb, the address, the creation time and `retries`, plus
  `armed` for a stuck run. The store answers `Duplicate` for a known id (`store/results.rs:75`). When that message is pending, the run is skipped. When
  it ended as failed, cancelled or purged, the call sends again, with the id of that outcome in the hash: else a bulk retry
  from before a repair would block the one after it for 7 days.
  So calling until `more` is false ends, also when the runs have not handled the first message yet. A run that fails
  again has one more in `retries`, so a new id.
- The limit of 1000 rows of the list does not hold here. The call pages on until 1000 messages were sent or no row is left, as
  `bulk_retry` of messages does (`runtime/system.rs:2063`). `more` is true only when one more run could be acted on.
- `{}`, or `stuck` alone, is a `400`: no accident on every run. `"prefix": ""` says every run on purpose.
- Cost: up to 1000 small transactions in a row, as `POST /messages/bulk-retry` has now (`runtime/system.rs:2051`): some
  seconds. Not one transaction; what was sent before an error stays sent.
- Fails: `404 no-such-projection` for a filter on a node without the list. A run without a match, gone, or that cannot
  be retried is skipped; the list says why in `notRetryable`.
- One log line per call, with the token's name.

## The ready-made actors: no routes, decided per actor

Their contracts are registered, their states are bounded and `GET /actors/states?prefix=<type>/` lists them. A route per
actor would repeat a contract by hand.

| Actor | Read | Act | A route? |
| --- | --- | --- | --- |
| Scheduler | `GET /actors/states?prefix=cicada.scheduler/`: `schedule`, `target`, `nextRun`, `lastRun`, `runs`, and `paused` of the view | send `Run`, `Update`, `Start`; pause and resume the mailbox | No. One call shows all. A `nextRun` well in the past means the chain ended: `Start` |
| Permit pool | its state: at most 1000 holders and 1000 waiting | send `Resize`, `Audit`, `Release` | No |
| Placement pool | its state: at most 1000 nodes, holders and waiting | send `Drain`, `Undrain`, `Gone`, `Configure`, `Release` | No |
| Dead letters | see below | see below | No |
| The others | their state | send | No |

What helps more than routes, and costs little: `@helico-tech/cicada` exports typed references of these actors, written by
`cicada-ts gen --contracts docs/reference/contracts`. Then `cicada.send(Permits("builds"), "Resize", {capacity: 0})` is
checked by the compiler. No new wire form.

**Dead letters.** A failure screen should stand on `GET /outcomes?status=failed` and `POST /messages/bulk-retry`, which
have paging, need no setup and mark what was retried. The letters are keyed by the id of the failed message, so
`bulk-retry` with those `ids` sends them again while the outcomes are kept. A redrive of many inside the actor is a bad
idea: one target that is gone rejects the whole turn, and one turn per letter writes the whole state each time. What is
missing is to clear the letters: add one message `DiscardAll { before? }` to the actor. That is a contract change, not a
route.

**Since when.** Neither pool saves a time for a holder or a waiting request, so a UI cannot say how long one waits. Add an optional
`since` to `PermitHolder`, `WaitingRequest`, `PlacementHolder` and `PlacementAsk`: the store time of the turn that granted or
queued it. It changes both contracts and `docs/reference/contracts`, and needs no route.

**Refusals** (`Gone` of a live node) show only in the outcome of the message. That is a gap of every send, not of these
actors. The right place is a `wait` on `GET /messages/{id}`, which is the area of the core routes. Until then a client
polls, as `waitOutcome` of the TypeScript client does.

**Settings that a start resets** (`ensure`). To hold a scheduler or a permit pool across a deploy, pause its mailbox: the
flag is of the actor, and `ensure` does not touch it. For a permit pool the releases wait too, until the resume. A
placement node keeps its `Drain`. This needs a sentence in the guide, no API.

**Settings that are fixed** (rate limiter, debouncer, batcher, heartbeat watch, supervisor, `maxWaiting`). If the core
routes get a call that replaces the state of an actor (core-2), it covers all of them. Otherwise one `Configure` message
per actor, as the placement pool has.

## Decisions

1. **The list stands on the projection.** Not chosen: reading the actors directly. A status is inside the state, so that
   needs an index on a field of the state in the core's table. Every turn of every actor would pay for it, and the core
   would know flows.
2. **All flows, always.** Not chosen: `FlowRuns::all()` next to `of` and `named`. A list that leaves out a flow without
   a sign is the gap itself.
3. **One view for a run in the list and alone.** Not chosen: a smaller type for the list. A UI wants one component.
4. **`include` on the run.** Not chosen: `GET .../steps`. The page of a run wants the status and the steps of one moment,
   in one call.
5. **A worker token may use `include`.** ADR 0122 kept the input and the journal out. A worker can lease the turn with
   the whole state, so this gives it nothing new. The list is closed to it, as every listing is.
6. **`stuck` is a field, not a status.** Not chosen: a sixth `FlowRunStatus`. The state still says `running`, and the
   engine, the fixtures and TypeScript share that value.
7. **`retry` covers stuck runs.** Not chosen: a verb `resume`. The person at the screen wants one button.
8. **`endedSince`, not `since`.** An incident is about when runs failed. For the start the newest-first order is enough.
9. **Counts have a route, `GET /flows/stats`.** Added when the areas were merged, as a UI needs totals over the whole filter
   and not over a page. One grouped count over `projection_rows` by the filters `type` and `status`. ADR 0102 promises no
   sums for projections in general; this is one query for this list.

ADR 0122 (input and steps are readable, stuck runs, the list) and ADR 0102 (sources by contract) each need an
amendment.

## Left out

- The error of a step with a retry policy of its own. The state keeps only the count (`tries`, `flow.rs:1086`); the error
  is in the log (`flow.rs:5162`). To show it, the state needs a field: `FLOW_VERSION` 4, both engines and the cases of
  `fixtures/flows.json`. Worth a task of its own; `lastError` is null until then.
- Bulk delete of runs. `Flow::keep` removes ended runs, and a bulk delete by address belongs to the core routes. If
  that does not come, this area needs one.
- A pin at the start. `PUT /actors/{type}/{key}` with a pin and then `PUT /flows/...` works, and it is rare.
- A filter on the failure text.
- Attempts, start and duration of each step. The journal saves only when a step ended. To show them the journal needs new
  fields: a new flow version, both engines and `fixtures/flows.json`. A UI of a user asks for this, so it is step 9 in the
  README.
- An event stream of flow runs. The projection's own is there.
- Mounting the flow routes on every node (flows-2). `App` must not know `cicada-actors`. The stock server has them.
- The flow routes in the served document (flows-5): decided already, and part of the merge. `flow_routes` must then hand
  over its document, which it throws away now (`routes.rs:65`).

## Risks

- Every flow now costs one projection write per commit of a run, on every node that declares the list, and each reads
  the whole state. Before, that was only for named flows. For runs with large states this is real work. Hints of one run
  that come together are done once.
- `takes` is new behaviour in the runner, which has careful rules about hints and scans. It needs tests for a type that
  is registered late, removed, or changes its contract.
- The rule for a flow looks at the contract. A host's own actor with `Continue`, `input` and `journal` counts as a flow for the
  routes, as today. The list leaves it out with a warning.
- `stuck` depends on the outcome for its error. After 7 days, the default, only the fact is left.
- Bulk ids rely on kept outcomes. A repeat after the retention can send a second `Cancel` or `Retry`; both are harmless
  or refused by the run.
