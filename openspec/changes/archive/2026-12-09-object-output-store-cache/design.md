# Design

Two sibling changes grouped by ADR 0083: `object-output-store-cache` (this folder) and `object-output-store-expire`.
One builder builds both here; the expire folder keeps only its proposal and gets no design, spec delta or tasks of
its own, and both are archived together. Both extend `ObjectOutputStore` of 0.33.2 (ADR 0095, ADR 0096, the designs
in `archive/2026-12-09-object-output-store*`). The layout, the guard, the call id, the generation and every rule of
ADR 0095 stay as they are. Additive, nothing breaks: a patch release. One crate: `cicada-containers`.

## The cache: what the node remembers of each log's end

1. **What and where.** In memory, in an `Arc<Mutex<..>>` that clones share; a value made by `new` starts empty. Per
   container root `C`: the generation id and the `End` the store already computes (cursor, line count, next page
   key), with a use counter for the bound. An entry is written only by a call that read `gen` first and then learned
   the end of that generation: `find_end` in `log_end` or `append_logs`, or a successful append (its second read of
   `gen`). Reason: Factory's ask, with no layout or request change for other values. Not taken: an object in the
   store (an extra write per page, a layout change); a cache per process shared by all values (no gain, global
   state).
2. **`append_logs`.** Step 1 stays: GET `C/gen`, so `Some(after)` with no `gen` is still `Conflict` and writes
   nothing. When the entry's generation is the one read and its cursor equals `after`, the call skips `find_end` and
   creates the remembered next page; otherwise it lists as today. Steps 3 and 4 stay: `AlreadyExists` reads the page
   (own call id: stored, then step 4; another: `Conflict` at once), then GET `C/gen` again (changed: restart). Cost:
   3 requests, no list. **Why it is safe** (two facts, also for the rustdoc): the remembered page exists in `G`, as
   `G` was read at the entry's start and at steps 1 and 4, ids never return, and ADR 0095's cleanup never deletes a
   live generation's objects; and every page key follows an existing page, so the remembered next key is free only
   while that page is the last. A create there that succeeds proves `after` is the stored cursor; one that collides
   gives `Conflict`, as after a listing. Not taken: skipping the first read of `gen` (2 requests,
   but a removed container would get a page written into its dead generation, against the rule "`Conflict` and
   writes nothing").
3. **`log_end`.** GET `C/gen`; when it names the entry's generation, a `head` of the remembered next page key:
   absent means the remembered end is still the end, found means another value appended, and the call lists as today
   and replaces the entry. Cost: 2 requests, no list (5 when another value appended). Exact as today's `log_end`: the
   same two facts, and a read overlapping a `remove` may still give an earlier end of the old generation, as
   ADR 0095 allows. Not taken: answering from memory with no request (an idle round would cost 0, but `log_end` could
   then be arbitrarily old when another node writes, and a host reading line counts would see old ones; safe for the
   archiver only through extra `Conflict` rounds); no `log_end` cache (the idle round stays at 4 requests, 2 lists).
4. **Stale answers.** `log_end` gives no answer staler than today's, so the archiver and the container actor read the
   runtime from a true cursor. A stale entry is only ever used after step 1 confirms its generation, and then either
   its next key is free (the end is right) or it collides (`Conflict`, nothing stored); the archiver reads the cursor
   again next round and the actor's `drain` at once. A line is never stored twice or lost.
5. **When an entry goes.** On `remove` and `expire` of that container by this value (first, before the delete of `gen`);
   on a collision with another call's page (the next call is cold), a restart, any error, and a `gen` that is absent or
   names another generation. Entries replaced out of order (two tasks of one node) are harmless: each use re-checks.
   Bound: 1024 entries (about 250 KiB); a new container in a full cache drops the least recently used entry, found by a
   scan. Factory runs at most 4 containers per node, so a full cache means hundreds of finished containers. Not taken:
   clearing all when full (drops live entries too); the `lru` crate (a dependency for 20 lines); a time to live (a
   clock, and still unbounded in a burst).

## Requests (warm: the value remembers the end; cold: a new value, or after a restart of the node)

| Call | 0.33.2 | Warm | Cold |
| --- | --- | --- | --- |
| `log_end` | 4; 1 for nothing stored | 2, no list; 5 when another value appended | 4 |
| `append_logs` | 6; first 5; +1 for a retried write that landed | 3, no list; same +1 | 6; first 5 |
| archiver round, idle | 4 (2 lists) | 2 (0 lists) | 4 |
| archiver round, one page | 10 (4 lists) | 5 (0 lists) | 7 (2 lists): its `log_end` writes the entry |
| `expire` | — | 1 list per 1000 objects under `containers/`; per expired container 1 list and `remove` | same |

A collision with another call's page gives `Conflict` before the second read of `gen`: 6 cold, 3 warm. Each further
page of a round costs 3 instead of 6. Every other call keeps its count. Factory's node with 4 running containers and
the 2 s round: about 4 requests a second instead of 8, and no lists instead of 4 a second. In
`each_call_makes_the_requests_of_the_table` the append after the first becomes 3 and `log_end` 2; two more values
built by `new` on the same wrapped store pin the cold counts, one `log_end` (4) and one `append_logs` (6), as a cold
`log_end` writes the entry and makes the next append warm.

## `expire`

6. **Meaning.** As `FolderOutputStore::expire`: `with_retention_days(NonZeroU32)` on the store, `expire()` gives how
   many containers it removed, 0 and no request without a retention, called from an `App::task` such as hourly. It
   removes each container under `<prefix>/containers/` whose name the store makes (`is_safe_name` moves from
   `folder.rs` to `outputs/mod.rs`) and whose last write is at least that many days old. It tries every container,
   then fails with the first error. A container with only dead objects (no `gen`) counts as one too. Its errors name
   the container by its safe name and the cause, never a key, the prefix or a host path, as ADR 0095 requires; the
   full error goes to `tracing` at debug level.
7. **Last write: the newest `last_modified` of the container's objects, from one `list` of `<prefix>/containers/`.**
   It reads no object and changes no layout, so ADR 0095 needs nothing new. The time is the object store's, compared
   with the node's clock; minutes of skew do not matter against days, and a time in the future is kept. A long, live
   log stays, as its newest page is new. Not taken: a time in the layout (a write per append, against the cache's
   aim, and a layout change); per container `head` of `gen` plus the lists of `find_end` and `files/` (4 requests per
   container: cheaper only for logs over a few thousand pages, which Factory does not have); a bucket lifecycle rule
   (deletes old pages of a live log).
8. **Removal.** For each old container, one more `list` of `C/` just before, as the folder store checks again under
   its lock: still old, then today's `remove` path (drop the entry, delete `gen`, list, read `gen`, delete the dead);
   empty, as when another node removed it meanwhile, then it is skipped and not counted, as in the folder store.
   Cost per run: one list request per 1000 objects under `containers/`, and per expired container 1 list, 3 requests
   and the deletes. Not taken: no second look (the window becomes the whole scan instead of one request).
9. **The race with a writer.** There is no lock. A write that lands after the second look and returns `Ok` before the
   delete of `gen` is lost, as a quiet run is in the folder store; a `put_file` there lands in the dead generation. An
   append whose second read of `gen` comes after the delete restarts and, with `Some(after)`, gets `Conflict` and
   writes nothing, on any node, warm or not; the archiver then reads `None` and stores the running container's log
   again from the start in a new generation. The docs tell hosts: choose days longer than the longest quiet run;
   every node that runs the task lists the prefix, so run it on one node or at a longer period; several at once are
   safe. The count may then include a container another node removed at the same time.
10. **A store method, not a trait method.** As the folder store has it; the container actor never calls it. Not taken:
    a trait method with a default of 0 (would hide that a host's own store cannot expire, and widens the trait).

## ADR

None. The cache is in memory and can go in any release without touching data; its safety rests on ADR 0095's rules
unchanged (generation ids never return, the cleanup never deletes the live generation). `expire` repeats the folder
store's public API and reads only listing metadata. The last ADR is 0096; 0097 stays free.

## Tests (in `outputs/objects/tests.rs` unless named)

- The request table, warm and cold, as above.
- Two values on one `InMemory`, as on two nodes: B appends after A; A's warm append after its old cursor is
  `Conflict` in 3 requests and stores nothing, and drops A's entry; A's next `log_end` is a cold 4 and gives B's end,
  the one after it 2; with no collision first, a `log_end` that finds B's page costs 5; lines once and in order.
- B removes; A's warm append with `Some(after)` is `Conflict` and writes no object (keys unchanged); A's `log_end` is
  1 request and empty. The existing overlap test (`an_append_that_overlaps_a_remove_runs_again_and_conflicts`) runs
  again with a warm value: the restart lists and conflicts. The eight-appends test keeps passing.
- `a_page_gone_between_list_and_get_restarts_the_call` breaks as written: a warm `log_end` never reads page 1. It
  calls `log_end` on a new value on the same wrapped store, so the listing path still runs.
- Bound: appends to 1025 containers; the first is cold again (6), the last warm (3).
- Archiver, in `objects/tests.rs`, where the private `Wrapped` lives (`LogArchiver` and `FakeRuntime` are public
  there; paused time): an idle round over a warm value costs 2 requests and no list, a round with new lines 5, a
  cold round with one page 7; two archivers with two values on one `InMemory` store every line once.
- `expire` on `LocalFileSystem` with mtimes set by `File::set_modified`, as the folder tests do: 31 and 29 days with
  30 gives 1; a log with pages 40 days old and one a day old stays; a container of only dead objects goes; objects
  under `containers/notes/`, under `probes/` and beside the prefix stay; no retention is 0 with no request; a write
  before the second look keeps the container (the builder adds the before hook to `Wrapped::list`, which today only
  records; hooks run on `list_with_delimiter` alone), and an empty second look is not counted; a failed
  delete still removes the other old container and gives the first error; the expiring value's entry goes; the
  request counts of one run; no error message holds a key, the prefix or the temp dir's path.

## Docs handoff (nothing breaks)

No doc block, link, anchor, guarantee row or skill route breaks: the API is additive. The handoff asks for:
`docs/guide/containers.md`, "Share outputs between nodes": the **Requests** bullet with the new counts, that a value
remembers each log's end in memory (clones share it, a new value or a restart starts cold), so give one value to the
archiver and the actors of a node; the **No expire** bullet becomes **Expire** (retention, last write as the object
store lists it, cost per run, the race and the advice of decision 9, one node per prefix). "Retention": the limit bullet
that says `ObjectOutputStore` keeps outputs until `remove`, and the paragraph "Folders whose actor is gone", which gains
the object store (a `no_run` doctest is optional). `docs/how-to/upgrading.md`: an "Upgrade to 0.33.3" section (no break;
fewer requests; `expire`; the layout is unchanged, so 0.33.2 and 0.33.3 nodes can share a prefix, the old ones at the
old costs, and an `expire` on a new node also removes containers old nodes left). `docs/architecture.md`,
`cicada-containers` row: the remembered end and `expire` of `ObjectOutputStore`. The rustdoc of `ObjectOutputStore` (its
Requests and No expiry paragraphs) is the builder's. ADR 0095 keeps its 0.33.2 costs and its "no expire" as history.

## Size

Four tasks plus the finishing checks: (1) the cache, its bound and drop rules, the warm `append_logs`, with the
request-table, two-value, remove, restart and bound tests; (2) the warm `log_end`, with its counts and the archiver
tests; (3) `expire` and `with_retention_days`, `is_safe_name` moved, with the expire tests; (4) rustdoc, CHANGELOG
and `docs-handoff.md`. Finishing: the crate checks of `cicada-containers` (`--features objects`, `objects-aws`,
`objects-azure` alone), `cargo test --workspace`, and `openspec validate object-output-store-cache --strict`. No E2E
class changes; the S3 and Azure runs of `ObjectStoreDockerTest` pass unchanged.

## Open questions

1. Should ADR 0095 get a status note that later changes lowered its costs and added `expire`? Pick: no; the guide
   and rustdoc hold the current table, and accepted ADRs are not rewritten.
2. `expire`'s list grows with every object kept: about 300 requests per run for 300 000 objects. If Factory keeps
   long retentions on many nodes, a later change could scan only the containers listed by `list_with_delimiter`.
