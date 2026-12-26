# Actors, messages, outcomes, types, projections, stats

Seven new operations. Eleven existing ones get new filters or fields. Nine others only change scope. All routes are in `cicada-axum`.

Paths below: `system` = `crates/cicada-core/src/runtime/system.rs`, `pg` = `crates/cicada-core/src/store/postgres/store.rs`, `lite` = `crates/cicada-core/src/store/sqlite/store.rs`, `memory` = `crates/cicada-core/src/testing/memory.rs`. Every store change is made three times: `pg`, `lite` and `memory`, plus a line in `store/handle.rs` and cases in the conformance suite.

## Migrations

The schema is at 18 on both stores. Each step below is additive in SQL: a running node of version 18 keeps working, but cannot open the migrated database again.

| No. | Change | Why |
| --- | --- | --- |
| 19 | `actor_types.paused`, false by default. Partial index `actors_paused ON actors (address)` where paused | Type pause, paused filter, bulk resume, count of paused |
| 20 | `outcomes.dismissed_at`, null. Partial index `outcomes_open ON outcomes (finished_at, message_id)` where status is `failed` and both `retried_by` and `dismissed_at` are null | Open failures |
| 21 | `actors.claimed_at`, `outcomes.node`, `outcomes.started_at`, all null | Which node ran a message, and how long |
| 22 | Index of the correlation id on `messages` and on `outcomes`, both partial (only rows that have one) | Search by correlation id |

- On PostgreSQL the two indexes of 22 must be **hash** indexes. A correlation id may have 1,000 characters (`limits.rs:20`), so up to 4,000 bytes. A B-tree entry stops at about 2,700 bytes, and then the insert of the outcome fails, and with it the commit of the turn. On `outcomes` it is an expression index on `envelope->>'correlationId'`, so no column and no change of the write code.
- On SQLite they are plain partial indexes; on `outcomes` over `json_extract(envelope, '$.correlationId')`. The query must state the same expression and condition literally.
- Index builds run inside the migration, as now. With millions of outcomes the build of 20 and 22 can take minutes, and writes wait. The changelog must say so.
- A type pause holds only once every node that claims runs the new version: an old node's claim does not read the column. The same goes for `node` and `startedAt`, which an old node does not write; a turn claimed by an old node can show the start of an earlier turn until then.

## Types

### POST /types/{name}/pause and /resume (new, core-1)

- For: "stop everything of this type now", also actors that are created later.
- How: one new store method `set_type_paused(name, paused) -> bool`. The claim already asks `actor_types` for the types registered with the claimer's hash: `pg:1980` and `pg:2107`, `admitted_types` at `lite:231`. Add "and not paused" to these three places. On SQLite the pairs are joined with `OR`, so write
  `WHERE ({pairs}) AND paused = 0`; without the brackets only the last type is held. The conformance case claims with two
  types and pauses the first. Workers over HTTP go through the same claim. Resume on PostgreSQL sends the `NOTIFY` of the type name, as `set_paused` does (`pg:2322`), and the system wakes its loop.
- A replaced contract keeps the pause, as the `UPDATE` at `pg:444` and `lite:761` names its columns. Removing the type removes the row and the pause.
- Cost: nothing extra per claim, except this. On PostgreSQL `actors_due` starts with the time, so the overdue actors of a paused type are walked in the index at each claim. That happens today for a type without a running host too. 100,000 waiting actors should cost some milliseconds per claim; this is an estimate, not measured.
- Failures: `404 no-such-type`.
- It changes guarantee S8 ("an instance that is not paused is eventually claimed"), so it needs an ADR and a new line in `docs/architecture.md:150`.
- A claim that began just before the pause may still commit: that is a running turn, which finishes.
- `ActorView.paused` stays the actor's own flag. A client that shows why an actor is idle also reads `paused` of its type.

### GET /types, GET /types/{name} (changed)

`TypeView` gets `paused`. `TypeDef` is what a host registers, so the flag comes from the store beside it, not in it. A `read` or a `worker` token suffices, so there is no `403`, as now.

## Actors

### GET /actors, GET /actors/states (changed, core-4)

- New query parameter `paused`. A field `paused: Option<bool>` in `ActorFilter`, and one condition in `prefix_page_in` (`pg:1023`, `lite:859`).
- `paused=true` reads `actors_paused` in address order: cheap. On SQLite name the index (`INDEXED BY`), as it has no statistics here. `paused=false` walks the prefix.

### POST /actors/bulk-pause and /bulk-resume (new, core-1)

- For: hold or release one tenant or one set of labels.
- How: one new store method `set_paused_many(selection, paused, limit) -> (count, more)`: select at most 1,001 matching rows that do not have the wanted flag, in address order and locked, and update the first 1,000. One transaction. The address order is that of commits (`pg:2895`), so it adds no new deadlock pattern.
- 1,000 changed addresses are above the 100 that one transaction reports (`change.rs`), so `GET /changes` sends one `resync`. A UI lists again, and every projection runner on every node scans all its actors, once
  per call. Holding 100,000 actors this way is 100 such scans: for a whole type, pause the type.
- Pausing N actors by repeated calls walks the already paused ones again each time. Fine up to some 100,000. For a whole type, pause the type.
- Failures: `400` for no selection, both, or an empty prefix.

### POST /actors/bulk-delete (new, core-3)

- For: clean up a test tenant, or empty a type before `DELETE /types/{name}`.
- How: no store change. List one page of 1,000 addresses, then call `delete` (`pg:1835`, `lite:1921`) for each. A child that already went with its parent answers `Absent` and is not counted. `more` is whether the page had a next one.
- Cost: about ten statements per actor. 1,000 actors are seconds on a local database and can be much more on a distant one. If the client goes away the work stops after the current actor; repeat the call.
- One very large tree is still one transaction, with the limit that `docs/operations.md:422` describes.
- Actors created meanwhile are not covered. Pausing the type does not stop creates, so repeat until the type is empty.

### PUT /actors/{type}/{key}/state (new, core-2)

- For: repair a state, above all one that no longer decodes, without losing mailbox, children and parent.
- Checks before the write: those of a create, in the same order (`system:1501-1536`): registered type, depth and NUL, not null, schema through the door's `SchemaCheck`, and the decoder on a node that hosts the type. Take them out of `create_actor_checked_with` into one function.
- New store method `replace_state(address, state, expected_version)`, one transaction under the lock of the actor's row:
  1. No row: `404 no-such-instance`.
  2. A lease that is valid at store now: `409 turn-running`. A turn read its state at the claim and its commit does not compare versions (`pg:3241`), so a write in between would be overwritten without a word.
  3. Another version: `409 state-version-changed`, with the version now in the detail.
  4. A lease that ran out: clear it, so that the stale turn cannot commit over the repair. Add 1 to `lost_claims` of its message, as the next claim would have done (`pg:2002`), or a message that kills nodes gets a free try.
  5. Write the state, version + 1, and add the address to the change hints.
- The higher version makes every projection read the actor again, through the hint and the lag scan. `lastTurnAt` stays.
- Recipe: pause the actor, `GET` it until no turn runs, `PUT` the state, resume, then bulk retry with `address` and `since`. Without the pause, a busy actor can answer `409 turn-running` many times.
- Not covered: a delete and create between read and write gives a new actor that may have the same version. Rare for an operator action, and accepted.
- The schema does not know what a state means. A hand-edited journal of a flow can pass the check and still break the run. The guide must warn.
- Needs an ADR: until now only a turn changes a state.

### GET /actors/{type}/{key}, …/children, …/mailbox, …/turn, GET /changes, GET /watches (scope only)

These need `read` now. `RunningTurnView` also gets `startedAt`: the lease moves with each heartbeat, so today nobody sees how long a turn has been running. `GET /turns` and `GET /nodes/{node}` share that schema; their operations are in the area of nodes.

## Messages and outcomes

### GET /outcomes (changed, core-5, core-8, core-12)

New fields of `OutcomeView`: `retriedBy` (the column exists since migration 15), `dismissedAt`, `node`, `startedAt`. New filters:

| Filter | How | Cost |
| --- | --- | --- |
| `handled` | On `retried_by` and `dismissed_at` | With `status=failed&handled=false` through `outcomes_open`: one index seek per page. The status must stand in the SQL as a literal, or neither planner may use the partial index |
| `until` | A second bound on `finished_at` | None |
| `correlationId` | The index of migration 22, then a sort | Few rows |
| `messageType`, `errorContains`, `node` | A condition on `envelope`, `error` and `node`, without an index | Bounded, see below |

- **Bounded pages.** For the filters without an index, one page looks at no more than 10,000 outcomes, by an inner select with a limit. When that is reached before the page is full, the answer has what it found and a `next` that goes on after the last one looked at. So a page may be short or empty while `next` is set. No request scans the whole history. Clients must page until `next` is null, not until a page is empty.
- `outcome_page_sql` (`pg:1634`, `lite:252`) is already the hardest SQL of the listings, with three variants on PostgreSQL. This adds conditions and one outer select. Expect most of the work, and tests of the query plans, here.
- `node` and `startedAt`: the claim writes `claimed_at` in the `UPDATE` it does anyway (`pg:2026`, `lite:1379`). `finish` (`pg:1438`, `lite:1226`) gets the owner and that time from a commit and nothing from a cancel or a purge. No extra statement. Duration is `finishedAt - startedAt`.
- An upsert in `finish` resets `retried_by` when an old id is used again. It must reset `dismissed_at` too.

### GET /messages (changed, core-8)

- `messageType`: a condition with the same bounded page. `correlationId`: the column exists; index of migration 22.
- `overdue=true` answers "what waits longest". It does not sort all messages by time, which would need another index on every send. It reads `actors.next_due_at`, which is the time of the first message of each mailbox, through `actors_due`, and joins that first message. Actors with a valid lease and paused actors are left out. So it lists at most one message per actor: the ones behind it wait for it anyway.
- On PostgreSQL the index gives the order. On SQLite `actors_due` starts with the type, so SQLite reads and sorts all due actors: the size of the backlog, not of the table.
- Its cursor holds a time and an address. A cursor of the other form is `400`.

### GET /messages/{id}, GET /messages/{id}/caused (changed)

`MessageStatusView` gets `retriedBy`, `dismissedAt`, `startedAt`, and `node` for finished messages too. With these a UI can warn before a second retry. The retry by id stays as it is and still sends another copy.

### POST /messages/bulk-retry (changed, core-7)

- Its body is a new schema `BulkFailuresRequest`: `ids`, or any of `address`, `prefix`, `messageType`, `errorContains`, `since`, `until`. These are the filters of `GET /outcomes` with the same meaning, so the listing is the dry run.
- `address` is there because the prefix `order/7` also retries `order/71`. `until` leaves out failures that came after the operator looked.
- How: `bulk_retry` (`system:2051`) pages through `outcomes` with `status=failed, handled=false`. The store method `unretried_failures` goes. `enqueue_retry` with `once` (`pg:1924`, `lite:2020`) also checks `dismissed_at`.
- Each retry stays a transaction of its own.
- `bulk-cancel` keeps `BulkRequest`. Pending messages have no time of arrival, so `since` would mean nothing there.

### POST /messages/bulk-dismiss (new, core-6)

- For: "I have seen this and will not retry it". It takes the failure out of the open failures, out of `openFailed`, and out of the next bulk retry by filter.
- How: page through the open failures as bulk retry does, and one new store method `dismiss(ids) -> count`, a single `UPDATE` of at most 1,000 failed, visible, not dismissed outcomes.
- A retry and a dismissal at the same moment can both win. The outcome then has both marks. That does no harm.
- One message is `ids` with one id; `affected: 0` says that it was unknown, not failed, or dismissed already.

## GET /stats (changed, core-4, core-6, core-1)

- New counts `paused`, `running`, `due`, `openFailed`, and all counts per type in `types`. `due` is the backlog that can run; `pending` also counts what is scheduled for next month.
- How: group each count by the type in the address (`pg:2397`, `lite:2282`) and add up the total. Paused and running come from their own small indexes. `StoreStats` can no longer be `Copy`.
- Cost: the same rows as today, plus grouping. It stays a full count under the prefix.
- `failed` is always written now. It was nullable for servers that are long gone.
- `types` also shows a type that is no longer registered but still has failures. A registered type without anything is not in it.

## GET /projections (changed, core-14)

- New field `undeclared`: the names and versions in the store that this node does not declare. `DELETE /projections/{name}` needs those names, and nothing lists them today.
- How: one new store method that reads the table `projections` (one row per version). No migration, no real cost.
- The store does not know what other nodes declare, so the field says "not by this node" and no more. It has no row counts, as counting them can be slow.
- `GET /projections/{name}`, `…/schema` and `…/changes` only change scope.

## New problem types

`urn:cicada:problem:turn-running` and `urn:cicada:problem:state-version-changed`, both `409`. They go in the examples of the schema `Problem`. This fragment does not repeat `Problem`, as other areas add to the same list.

## Decisions

1. **A type pause is one flag on the type.** Not chosen: a pause by address prefix that also holds new actors. Every claim would compare each address with a list of prefixes.
2. **Replacing a state is refused while a turn runs.** Not chosen: write at once and fail the turn's commit by its version. The handler would run again after it returned, and its outside work with it (G6).
3. **`expectedVersion` is required.** Not chosen: an optional one. A repair that overwrites newer state without a word is worse than one more read.
4. **A route of its own for the state.** Not chosen: a field on `PUT /actors/{type}/{key}`. That route takes a `worker` token and promises to leave an existing actor alone.
5. **Dismiss marks, it does not delete.** Not chosen: `DELETE /outcomes/{id}`. The outcome is also the memory that a message id was used (S10).
6. **Only a bulk route for dismiss.** Not chosen: `POST /messages/{id}/dismiss` as well. It would do the same as one id. A client library can offer `dismiss(id)`.
7. **Bulk delete is one transaction per actor.** Not chosen: one for all. Trees have no size limit, and one timeout would undo everything.
8. **An empty `prefix` is refused in bulk actions on actors.** Not chosen: the rule of `BulkRequest`, where it means all. A script with an empty variable would delete everything.
9. **Short pages instead of more indexes.** Not chosen: an index on message type. Every turn would pay for a rare question.
10. **`types` is always in the stats.** Not chosen: a parameter for it. The rows are read anyway.
11. **No live hints for failures or queue depth.** Reading `GET /outcomes?status=failed&handled=false&order=desc&limit=20` is one index seek, so polling every 2 to 5 seconds is cheap. A hint per enqueue would be a flood, and the UI would read again after each one. Do not follow the oldest-first listing by its cursor alone: a slow commit can land just before the cursor. Read the newest page, or overlap by some seconds and drop ids seen before.

## Left out

- **History of each attempt, and the state before and after a turn** (rest of core-12). It needs a table that grows with every attempt. The outcome has the counts of attempts, failures and lost claims, and the last error.
- **A label filter on outcomes and messages.** They have no labels, and the actor may be gone. Labels work on actors; prefix and correlation id work here.
- **A patch of a state.** Read, change and replace with `expectedVersion` does the same.
- **Undo of a dismissal.** The message can still be found with `handled=true` and retried by id.
- **A rebuild route for projections.** Raising the version is the way (ADR 0102). For `cicada.flow-runs` a bug in the rows is Cicada's to fix with a higher version.
- **A dry run of bulk actions.** The listings take the same filters.
- **A listing of actors without their state but with their flags.** With the `paused` filter the main reason for it is gone. Add it when a UI asks.
- **Bulk purge.** `POST /messages/bulk-cancel` with a prefix does it, with the status `cancelled`.
- **Forced release of a lease, and a change of labels, pin or parent.** Decided before.

## For who merges this

- `BulkResponse`, `BulkRequest`, `RunningTurnView` and `TypeView` are changed here and may be used by other areas.
- Merge per method: this fragment has only some methods of `/actors/{type}/{key}`, `/types/{name}`, `/projections/{name}` and `/watches`.
- `scopes.rs` needs the third scope. Without it every operation here with `read` is an `operator` route.
