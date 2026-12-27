# Architecture

This document is the reference for Cicada's domain language, guarantees G1–G6, store requirements S1–S10 and HTTP
contract. Decisions are recorded in the ADRs in [adr/](adr/README.md); the tests that prove each guarantee are listed
in [guarantees.md](guarantees.md).

Priorities, in order: simplicity, ease of use, correctness. Throughput is not a goal.

Use this as a behavior reference. For a first implementation, start with the [core tutorial](guide/core.md).

| Look up | Section |
| --- | --- |
| Model and terminology | [Scope](#scope), [domain language](#domain-language) |
| Guarantees and backend requirements | [G1–G6](#guarantees), [S1–S10](#store-requirements) |
| Turn outcomes, failures and control effects | [Turn semantics](#turn-semantics) |
| Custom executor or worker protocol | [Remote leases](#leases-outside-the-node), [workers](#workers) |
| Wire validation and routes | [HTTP contract](#http-contract) |
| Live actor views | [Change hints](#change-hints) |
| Tradeoffs and limits | [Design notes](#design-notes), [limitations](#known-limitations) |

## Scope

A library embedded in Rust services. Every service that runs an `ActorSystem` is a **node**. Nodes are peers that
coordinate only through one shared transactional store (PostgreSQL, or SQLite for one host). An actor is a row of
state plus a mailbox; it occupies memory only while one message is being handled.

| Decision | Choice | Consequence |
| --- | --- | --- |
| Topology | Embedded peer nodes, one shared store | No coordinator and no cluster protocol. |
| Runtime | tokio; the HTTP API is an axum `Router` | Services that host actors are tokio services. axum supplies HTTP; `serve` starts only with auth (ADR 0090): scoped bearer tokens from the host's `App::tokens` or `App::tokens_with`, which only `serve` calls (ADR 0087), the host's own layer (`App::host_auth`), or an explicit `--no-auth`, with which it refuses the requests of web pages by their `Host`, `Origin` and `Sec-Fetch-Site` (ADR 0112); there is no tokens file. `dev` serves without auth behind the same check (ADR 0114). |
| Long work | Lease + heartbeat | A handler may run for minutes. A turn whose node dies can run again on an eligible executor, until its message reaches the claim limit. |
| Retries | Per message, at dispatch | The policy the sender attached counts, or else that of the actor type (ADR 0119); a failed run puts the same message back until the policy is exhausted. |
| Validation | serde at the turn; the registered JSON Schema at the HTTP door | JSON Schemas are generated (schemars) and published. A send and a create over HTTP must match them on every node; a node that hosts the type with the registered contract also decodes with serde, and serde stays the only judge at the turn (ADR 0026). |
| Messaging | One-way send only | A reply is an ordinary send to the sender's address. |
| Mailbox + state | One transaction boundary | State, outgoing messages and message completion commit atomically. |

## Domain language

| Term | Meaning |
| --- | --- |
| Node | A service running an `ActorSystem`. Sends messages, serves the HTTP API, and runs turns for the actor types it hosts. |
| Store | The shared durable backend: mailbox, state store, type registry, the atomic commit, and the only clock. |
| Actor type | A definition: a ref type with its type name and its message family, a state type, and a handler that takes the messages of that family. In Rust: an implementation of the `Actor` trait. A type that keeps no data has the state `NoState`, stored as `{}`. A message the type cannot decode fails; there is no policy for it (ADR 0018). |
| [Contract](#contract) | The published description of a type: type name, message type names, and the JSON Schemas generated from its types, the state's always among them. |
| Actor instance | One name of a type, created explicitly with its initial state, or by the first message to it when its type has a [first state](#first-state). Owns one state value, never absent and never JSON `null`, and one mailbox (ADR 0018). One life of an address, from its create to its removal: deleted and created again, the address holds a new instance (ADR 0024). |
| Parent | The actor whose turn created an actor as a child (`turn.create_child`). Stored with the child and fixed for life; none for an independent actor (`turn.create`, or a create from outside a turn). Removing an actor, by a delete or by its own stop, removes its children, theirs, and so on: its descendants (ADR 0019). The address stays `type/key`. |
| Claim owner | The node id or worker id a claim is made for. It is a routing identity, not an authenticated machine. |
| Pin | An optional claim owner fixed for one life of an actor, chosen at creation and separate from its address and parent (ADR 0052). Only that owner may claim its turns; children do not inherit it. |
| Label | A name and value pair on an actor, fixed at its create for its life (ADR 0098). A name matches `[a-z][a-z0-9._-]*`, at most 100 characters; a value has 1 to 100 characters and no control character; an actor has at most 16. A child has its parent's stored labels and its own, its own value winning, merged by the store at the commit; an independent create inherits none. A node's `label` (ADR 0048) is another thing: one display string of a node's configuration. |
| [Ref](#ref) | An actor's address: a type name and a key, `type/key`. |
| Child key | A short, stable key for a child (`ActorAddress::child_key`, ADR 0099): 12 characters of lower-case base32 (`a-z2-7`) of the first 60 bits of SHA-256 over the parent's canonical address, a `0x00` byte and a name the parent chooses. The rule never changes, and `fixtures/canonical.json` holds its cases (`childKeys`). Cicada never chooses a key on its own. |
| [Watch](#watch) | A stored pair of a target and a watcher (ADR 0018, ADR 0023). |
| Watcher | The actor a watch tells. Its message family declares `Failed(cicada::Failed)` and `Stopped(cicada::Stopped)`, or a watch of it is refused. Removing a watcher removes its watches; the watches on it as a target stay. |
| [Notification](#notification) | A `Failed` or a `Stopped` that the store writes into a watcher's mailbox in the transaction of the event. |
| Cause | Why a message ended `failed`, in its `Failed` (ADR 0028): `handler`, `node`, `refused`, `timeout`, `message`, `state`, `commit` or `claim-limit`. The node decides it where it decides that the message fails and hands it to the store with the commit (see Turn semantics). A closed set: a new value changes the contract of every type that watches. An observer is not told it. |
| Message | A typed envelope addressed to one instance, with a delivery time. The store counts its claims (`attempt`), its failed runs that were retried (`failures`) and its lost claims (`lostClaims`). |
| Mailbox | An instance's pending messages, ordered by delivery time. |
| Turn | One handling of one message: claim, load, run handler, commit. |
| Effects | What a handler produces: new state, sends, creates (independent or child, by a typed ref or by an address), cancels, watches, stop, and control effects: pause, resume, purge and delete of another actor, and pause, resume and purge of its own (ADR 0024). Buffered until commit. |
| Commit | The single atomic write that applies a turn's effects, completes its message and writes the notifications of its event. It applies them in a fixed order: watches, outcome, cancels, deletes, creates, purges, pauses and resumes, sends, state, release of the lease, notifications. |
| Lease | A claim owner's exclusive, time-limited right to run a turn for one instance. |
| Epoch | Per-instance counter, increased on every claim. The fencing token for commits. |
| Lost claim | A claim that another claim replaced although its turn neither committed nor gave the lease back: its node died, its lease ran out, or its commit did not get through. The claim that replaces it adds 1 to the `lostClaims` of its message, which never goes back (ADR 0025). A [replace of the state](#replace-a-state) that finds the lease run out does the same (ADR 0143). |
| Claim limit | The most lost claims a node lets a message have (`NodeConfig::max_lost_claims`, 5 by default): a message with that many ends `failed` when the node claims it, without running (ADR 0025). |
| Outcome | The terminal result of a message: `done`, `failed`, `cancelled` or `purged`. |
| Observer | Code added to a node (`TurnObserver`) that is told when each of its turns starts and, once its commit succeeded, how it ended; a turn without a commit that the node saw succeed is dropped instead. It cannot refuse a turn or change what it commits, except that it may add headers to the turn's sends (ADR 0018): to all of them, to its timers or to the others (ADR 0032). The core uses none. |
| Timer | A send of a turn to its own actor with a delivery `At` or `After`, whatever the time asked for: a zero delay or a past instant counts. The kind of send an observer's header picks (`Sends::Timers`); the send method and the actor's type do not matter, and the store keeps no mark of it (ADR 0032). |

### Contract

A contract holds nothing of the ref (ADR 0021). Its hash leaves out the schemas' `description`s (doc comments), so a
reworded comment keeps the hash (ADR 0017).

It has a version (`Actor::VERSION`, 1 to 2³¹−1, default 1) and a base version (`Actor::BASE_VERSION`, the version of
what Cicada writes into the type, such as a flow's journal, 0 to 2³¹−1, default 0); its JSON form holds `version` only
when it is not 1 and `baseVersion` only when it is not 0, and the hash is taken over that form, so a contract at the
defaults keeps its hash (ADR 0100).

#### First state

A type can have a first state (`Actor::create_on_send`, ADR 0118): the state in which a message to an absent instance
creates it. The contract's JSON form holds it as `createOnSend`, only when there is one, and the hash is taken over that
form, so a type without it keeps its hash. The stores read it from the registered contract, so it works for a sender
that does not host the type. A node does not start when the first state encodes to `null`, breaks the limits of a state
(ADR 0029), cannot be decoded again, or differs between two calls of the function.

### Ref

A typed ref in code (`ActorRef`); its address text (`sync/acme`) on the wire, in state and in messages.

The key is one name (ADR 0021): serde writes the ref as one string (a struct with one string field, or a type written as
a string itself), or the ref is a unit struct or a struct that declares no field to serde, a singleton with the key `_`;
a ref that writes a unit and reads a string has no address.

A name is any non-empty text; in the key it keeps `A-Z a-z 0-9 . _ ~ -` and `:` and percent-encodes the rest, so a `:`
separates nothing.

### Watch

The target is one actor (`type/key`), the types under a prefix that ends at a dot (`billing` matches `billing` and
`billing.invoices`, not `billings`), or every type (`*`); it need not exist, and the watch survives its delete and
re-create.

A turn sets and removes the watches of its own actor (`turn.watch`, `turn.unwatch`), or watches one actor that must
exist (`turn.watch_existing`, ADR 0063): the commit sets the watch when the actor is there, and otherwise writes its
`Stopped` and keeps no watch; `ActorSystem`, HTTP and the command line set and remove watches from outside.

### Notification

There is one per watcher and actor, marked (`notification`) and named after the event's id (`<event>.0`, `<event>.1`,
…).

A `Failed` says that a message to a watched actor ended `failed`, and its cause; a `Stopped`, that an actor watched by
its address went away (`stopped`, `deleted`, or with its `parent`). The commit of a `watch_existing` whose actor is not
there also writes a `Stopped` (`deleted`, `by` null, `causedBy` the turn's message).

A notification that fails tells nobody.

## Guarantees

| # | Guarantee |
| --- | --- |
| G1 Serial | Turns of one instance never overlap, and at most one turn commits per epoch. An instance is one life of an address, from its create to its removal: a handler of an earlier life may still run for a moment after the actor was deleted and created again, and it commits nothing (ADR 0024). |
| G2 Atomic | State change, creates, sends, watches, the control of other actors (pauses, resumes, purges and deletes), message completion and the notifications of the event (a message that ends `failed`, an actor that goes away, an absent `watch_existing` target) happen all together or not at all. |
| G3 One outcome | Every accepted message reaches exactly one outcome. None is lost; none completes twice. |
| G4 Effects once | Effects inside the system, notifications included, are exactly-once. Handler execution and external side effects are at-least-once: a handler runs again only when its turn ended without a commit. A message whose claims were lost as often as the claim limit allows ends `failed`, whether or not its handler ever ran (ADR 0025). |
| G5 Order | Per instance, delivery follows `(deliverAt, seq)` and never happens early. |
| G6 No hidden retry | The runtime never re-runs a handler that returned. It re-runs a handler that failed only when the message's own retry policy, or else its type's, asks for it. |

A handler that calls an external system passes `turn.message().id` as idempotency key; `attempt > 1` tells it that an
earlier run may have got part-way.

## Store requirements

The backends are PostgreSQL and SQLite, each a cargo feature of `cicada` (`postgres`, `sqlite`), and the in-memory
store of the tests (feature `testing`). A host opens one as the public type `Store` (`Store::postgres`,
`Store::sqlite`, `Store::memory`) and reads what it holds through `ActorSystem`; the backend trait is private to
the core, so a store is not an extension point (ADR 0018). Every backend passes the conformance suite, test code of
the core (`crates/cicada-core/src/tests/conformance`).

| # | Guarantee |
| --- | --- |
| S1 Durability | An acknowledged write survives process and machine crash. |
| S2 Atomicity | `commit` applies all of its parts or none. `delete`, and a commit that stops, remove the instance, its descendants and their mailboxes together. A commit that ends a message `failed`, a commit that stops and a delete write their notifications with them. |
| S3 Per-instance linearizability | All operations on one instance and its mailbox have a single order. A read after an acknowledged write sees it. |
| S4 Lease exclusivity | At most one unexpired lease per instance. Each claim issues an epoch greater than any earlier one for that address, also across delete and re-create. |
| S5 Fencing | `commit` and `renew` succeed only with the current epoch. `renew` never shortens a held lease: it keeps the later of its expiry and store now plus the TTL, atomically (ADR 0037). |
| S6 Order | `claim_due` returns, per instance, only the pending message with the smallest `(deliverAt, seq)`, and only when it is due. |
| S7 No loss, no duplicate | A message leaves pending only by commit, cancel, purge or delete; a commit can end the pending messages of another actor, by a purge or a delete (ADR 0024). Message ids are unique across pending messages and retained outcomes. |
| S8 Liveness | An instance that is not paused and whose type is not paused, with a due head message and no valid lease, is eventually returned by `claim_due` to a claimer that keeps polling its type, holds the registered contract of the type, and is eligible for it: any owner when it is not pinned, else the owner it is pinned to (ADR 0052, ADR 0100). A paused instance is not claimed until resumed (ADR 0015), and no instance of a paused type, also one created during the pause, until the type is resumed (ADR 0140). |
| S9 One clock | Due-ness and lease expiry use the store clock only. |
| S10 Retention | Outcomes are kept for a configured period, which is also the dedup window. A message's retention policy can hide its outcome earlier or keep it longer; a minimal record stays for the whole dedup window. |

Claims admit only actors that are unpinned or pinned to the requesting owner, before the batch limit or any mutation of
the actor, its lease or message counters. `next_due_at` uses the same owner filter. A foreign pin does not consume a
slot or cause a busy dispatch loop; node rows and heartbeats do not affect eligibility. A claim also admits an actor
only when the claimer's contract hash for its type is the registered one, checked in the claim's statement on every
backend, and `next_due_at` leaves such actors out (ADR 0100). After a newer version replaced a type, an older node
finishes the turn it runs, claims nothing more of the type without spinning, and goes on with its other types. It then
checks creates and sends of the type like a node without it, and logs that once (ADR 0121). The same holds after a node
with `ActorSystemBuilder::replace_contracts` replaced a contract that the version rule refuses (ADR 0114).

**The pause of a type** ([ADR 0140](adr/0140-pause-a-type.md)) is a flag of the registration, `actor_types.paused`. The
claim reads it in the same row as the hash, on every backend and for a worker over HTTP too, and `next_due_at` leaves
the actors of a paused type out. It stops claims alone: messages queue up, creates are accepted and a running turn ends.
The flag of an actor is another one, which the pause of its type neither sets nor clears; `paused` of an actor, the
filter `paused` and the counts mean that flag alone. A new contract keeps the pause, and removing the type ends it.
`POST /types/{name}/pause` and `/resume` set and clear it, `404 no-such-type` for a type that is not registered, and
each view of a type has `paused`. Once a pause has answered, no turn of the type starts. For that every claim on
PostgreSQL holds a shared advisory lock of the schema, taken in the statement that reads its clock, and the pause takes
it exclusive once, in a transaction of its own after the one that set the flag: it waits for the claims that may not have
seen the flag. It gives up after 5 seconds, with the flag set: `503 claim-under-way`. A create, a send that creates and a
commit that creates lock the registration with `FOR KEY SHARE`, which holds off a removal and a replace and not a pause.
The resume wakes the loop of its node, and on PostgreSQL notifies the others with the
name of the type.

**A replace and creates at the same time**, on PostgreSQL. An actor gets the first state of the contract that is
registered when it is created, so a replace and a removal of a type wait for the creates under way. Creates share the
lock of the registration's row and would pass a writer that waits for it, for as long as they keep coming. So the writer
first takes the table `actor_types` in the mode `EXCLUSIVE`, for which PostgreSQL keeps a queue: creates that come later,
of any type, and the pause of a type wait until the writer has committed. That takes as long as the longest create under
way. When it takes more than a second, the writer lets the other creates go on for up to 3 seconds, in which it waits for
the row alone, and then queues for the table again, until it has a lock or the socket timeout ends it. Writers do this
one at a time, under an advisory lock of the schema; a registration applies the version rule again once it has that lock,
so of the nodes that start with one new contract only the first takes the table. A writer whose node goes silent with these
locks loses them after 5 seconds, by `idle_in_transaction_session_timeout` in its transaction. A registration that changes
nothing, or that the version rule refuses, takes none of these locks. Nor does a send to an actor that exists, a claim or a commit that creates nothing.

The SQL schema (tables `actor_types`, `actors`, `messages`, `outcomes`, `watches`, `nodes`, `workers`, plus sequences)
is versioned and migrated when a store opens a database; it is at version 28. `actors.state` is required in both stores,
so a store refuses an instance without a state. Migration 2 gave every instance without a state the state `{}` and
removed the registrations without a state schema (types that were stateless before ADR 0018). Migration 3 removed every
registration, because key fields left every contract, and rewrote `%3A` to `:` in `actors.address`,
`messages.actor_address` and `outcomes.actor_address` (ADR 0021); two old addresses that become one stop it. Migration 4
added the nullable column `actors.parent` and the index `actors_parent (parent, address)` (ADR 0019); every existing
actor is independent. It has no foreign key: the store removes a tree itself, as every removed mailbox needs its
`purged` outcomes. Migration 5 added the table `watches (target, watcher)`, both the primary key, with an index on
`(watcher, target)`, and the column `messages.notification` (ADR 0023); no existing message is a notification. Migration
6 added the column `messages.lost_claims` (ADR 0025); no existing message has a lost claim. Unlike the first, these five
are not additive: every node of the previous version is stopped before the first new one starts (a node of version 3
that keeps running deletes a parent without its children; one of version 4 writes no notifications; one of version 5
counts no lost claim, and on PostgreSQL its statements that read with `*` fail on the changed table). From version 6 on
both stores name the columns they read, so a later migration that only adds a column with a default can be additive
again. Migration 7 adds nullable `nodes.hostname`, `nodes.cicada_version` and `nodes.label` ([ADR
0048](adr/0048-node-details.md)); existing rows have none. It is additive: running schema-6 nodes keep working, but a
schema-6 binary refuses to open the migrated database, so it cannot restart or roll back. See the [node
table](operations.md#node-table) for these observability details and the limits of shared node ids. The table feeds
displays and optional [node-down alerts](guide/actors.md#node-down-alerts) ([ADR
0054](adr/0054-node-down-alerts-through-a-monitor-actor.md)); pins select eligible owners and leases fence turns,
independently of node status. Alerts neither change row retention nor turn the table into a death history. Migration 8
adds nullable `actors.pinned_to` and the partial index `actors_pinned_due` on `(pinned_to, type, next_due_at)` for
unpaused actors with a due time, beside `actors_due` (ADR 0052). Existing actors are unpinned. It is not safe with old
direct-store nodes: an already-running schema-7 node ignores pins, and a schema-7 binary refuses the migrated store.
Stop every old direct-store node and worker before migration; see
[the upgrade guide](how-to/upgrading.md#upgrade-to-0200). Migration 9 adds the table `workers`, the display-only list of
executors outside the node ([ADR 0084](adr/0084-a-worker-list-from-lease-requests.md)). It is additive: running schema-8
nodes keep working, but a schema-8 binary refuses the migrated database, so it cannot restart or roll back. Migration 10
adds the nullable column `actors.last_turn_at` ([ADR 0094](adr/0094-an-actor-keeps-the-time-of-its-last-turn.md)), with
no backfill and no index; every existing actor has none until its next turn. Every commit of the actor's own turn that
the store applies sets it to the commit's store time, in the statement that releases the lease; a restart in one commit
(PostgreSQL resets the row in place) sets it to null. It is additive: running schema-9 nodes keep working with the
columns they name, but their turns leave the time as it was, and a schema-9 node's restart of an actor in one commit on
PostgreSQL keeps the old life's time. A schema-9 binary refuses the migrated database, so it cannot restart or roll
back. Migration 11 adds `actors.labels` ([ADR 0098](adr/0098-names-labels-and-parents.md)), a JSON object (`TEXT` on
SQLite, `jsonb` on PostgreSQL), `{}` by default; the store merges a child's labels at the commit from its parent's
row. Migration 12 adds the GIN index `actors_labels (labels jsonb_path_ops)` on PostgreSQL, which a filtered listing
uses through `labels @>`, and is an empty step on SQLite, which filters with `json_extract` and no index, so that a
schema version means the same migrations on both stores. Migration 13 adds `actor_types.version` (default 1) and
`actor_types.base_version` (default 0) ([ADR 0100](adr/0100-a-version-per-type.md)). All three are additive: running
schema-10 to schema-12 nodes keep working with the columns they name, and a binary of an older schema refuses the
migrated database. Schema-10 nodes create actors without labels, so a child they create inherits none, and their
restart of an actor in one commit on PostgreSQL keeps the old life's labels. Migration 14 adds the tables of
[projections](#projections) ([ADR 0102](adr/0102-projections-rows-an-app-shapes.md)): `projections` (name, version,
complete, created_at), `projection_sources` (the creation time and version each projection version handled of each
source actor) and `projection_rows` (name, version, source, key, ord, filters, row), with indexes in read order
`(name, version, ord, source, key)` and by `source`, and on PostgreSQL a GIN index (`jsonb_path_ops`) on the rows'
`filters`; names, sources and keys sort with `COLLATE "C"`. Every removal of an actor (a delete, a stop, a delete and
create in one commit) removes its projection rows and handled snapshots in the same transaction. It is additive: a
schema-13 node never reads or writes the tables, but it deletes actors without their projection data, so every node
runs schema 14 before any node declares a projection. Migration 15 adds the nullable column `outcomes.retried_by`, the
id of the latest copy an operator's retry sent (ADR 0015). The store sets it in the transaction that accepts the copy,
so it lives as long as the outcome. The migration marks the failed and cancelled outcomes whose copy the store still
holds. It is additive, but a retry through a running schema-14 node sets no mark. Migration 16 adds the index
`outcomes_by_actor` on `(actor_address, finished_at, message_id)`, for the listing of one actor's outcomes, from
either end. Both stores read the actor at the very address apart from the longer addresses that a prefix matches, and in
order through this index, so without a status its first page reads a page of rows and not all of them. A listing by
address reads that actor alone. On PostgreSQL the planner chooses the index, and may sort the rows of an actor that has
few. SQLite sorts the outcomes of the longer addresses when they are at most 10,000; with more it goes by time. With a
status the actor's own outcomes count too, and a listing of the failed ones always reads the index by status. The
migration is additive. Migration 17 replaces the index
`outcomes_visible_until` by `outcomes_to_strip`, on the `visible_until` of the outcomes that have one and are not
stripped yet, so a sweep does not read again what it stripped before. It is additive: the sweep of a running schema-14
node uses the new index too. Migration 18 adds `actors.life` and `projection_sources.source_life`
([ADR 0102](adr/0102-projections-rows-an-app-shapes.md)). The store gives every life of an actor a number that no other
life gets: at the create, and at a restart in one commit. Claims, commits and a create that finds the actor leave it as
it is. On PostgreSQL it is the default of the column, from `epoch_seq`, the sequence of the epochs, so that no user of
the database needs a new grant; on SQLite a create takes it from the row `life` of `sequences`. No API shows it. On
PostgreSQL the migration runs in a transaction after that of the earlier ones, so that it never waits for a commit while
it locks `outcomes`. Existing actors and what was handled of them have 0, so no projection is built again. It is
additive. An older node that still runs creates an actor of SQLite with 0 and keeps the number when it restarts one of
PostgreSQL in its row, so the store compares the creation time next to the number. Migration 19 adds the nullable column
`nodes.settings` ([ADR 0127](adr/0127-what-a-node-is.md)), the settings a node runs with as JSON (`TEXT` on SQLite,
`jsonb` on PostgreSQL), which each heartbeat writes. It is additive: the row of a running schema-18 node has none.
Migrations 20 to 25 ([ADR 0130](adr/0130-find-open-failures-and-what-ran-where.md)) are additive too. Migration 20 adds
the nullable column `outcomes.dismissed_at`, and migration 21 the partial index `outcomes_open` on
`(finished_at, message_id)`, which holds the failures that were neither retried nor dismissed. Migration 22 adds the
nullable column `actors.claimed_at`, which every claim sets and every end of a lease clears. Migration 23 adds the
nullable columns `outcomes.node` and `outcomes.started_at`, which the commit of a turn writes from the lease to the
outcome of its own message, but not for a failure of the claim limit, where no turn ran. An outcome made again under an
old id starts with neither mark. Migrations 24 and 25 add the indexes `messages_correlation_id` and
`outcomes_correlation_id`. On PostgreSQL they are B-trees on a digest of the id (`hashtextextended`), as a B-tree
refuses an id of 1000 characters of 4 bytes; a statement compares the digest and the id. On PostgreSQL each migration
from 18 on runs in a transaction of its own. Migrations 21, 24 and 25 hold the writes to the table that they index, not
the reads, until the index is built; 20, 22 and 23 lock their one table for a moment. An outcome that a running
schema-19 node writes has no node and no start. While nodes older than 0.42.0 still run, a turn that such a node claimed
has no start, or the start of an earlier turn of that actor; from the moment that every node is on 0.42.0, each turn
that starts has its own.
Migration 27 adds the nullable column `workers.about` ([ADR 0139](adr/0139-what-a-worker-is.md)), what a worker says
about itself as JSON (`TEXT` on SQLite, `jsonb` on PostgreSQL). It is additive: a running schema-26 node writes none.
Migration 28 adds `actor_types.paused` ([ADR 0140](adr/0140-pause-a-type.md)), false by default. It is additive, but the
claim of a running schema-27 node does not read it, so the pause of a type holds only once every node is on schema 28.
The SQLite store sets up only a new or empty database: one without a schema version that already holds tables belongs to
another program, and opening it fails and leaves it as it was (ADR 0017).

A node's sweep (S10) removes expired outcomes and then strips hidden ones, in parts of at most 5,000, oldest first, each
its own transaction. A sweep that fails, or that a stop cuts off, keeps the parts it finished, and the next one goes on.
PostgreSQL skips the rows another transaction holds, so nodes that sweep at once share the work. SQLite finds a part on
a reader, holds the writer only to change it, and pauses 100 ms before the next, in which other processes on the file
get their turn.

## Turn semantics

1. **Claim.** An eligible owner atomically takes the lease of an unpaused instance of an unpaused type, with a due head
   message and no valid lease. Epoch and `attempt` each increase by 1. When the instance still holds a lease that ran
   out and that nothing cleared, the claim counts it lost: the message of that lease, still pending, gets `lostClaims` + 1. A message with as many lost
   claims as the node's claim limit is not loaded or run: the node commits it `failed` (see the table). Then the node
   tells its observers that the turn starts.
2. **Load.** State, the own ref and the message are decoded. If the message cannot be decoded (a type name the family
   does not have, or a payload that does not fit), no handler runs: the message ends `failed` with the reason, never
   retried, and the state stays as it was.
3. **Run.** The handler runs as a future. Effects are buffered in the `Turn`. The node renews the lease by heartbeat.
4. **Commit.** One write, fenced by the epoch: watches, outcome (or reschedule), cancels, deletes, creates, purges,
   pauses and resumes, sends, state, lease release, and last the notifications of a failure or a removal.

A create in a turn is independent (`turn.create`) or makes a child of the actor that runs the turn
(`turn.create_child`). Either is idempotent and leaves an existing actor untouched, but a child create never takes
over an actor: one that exists with another parent, or with none, rejects the commit. Creates of one address in one
turn must agree on being a child and on the pin (`None` against `Some` included); a conflicting second call fails
(`TurnError::Invalid`) without buffering that create. An existing actor keeps its pin; delete and create starts a
new life that may choose another. The `create_with` and `create_child_with` variants take `CreateOptions`; children
are unpinned unless explicitly pinned. `turn.create_raw` and
`turn.create_child_raw` are the same creates for an address and a state given as JSON, for a turn that does not know the
type when it is compiled (ADR 0028). At the call the type of the address must be registered (`TurnError::Invalid`
otherwise; `TurnError::Store` when the registry cannot be read), and a node that hosts the type with the registered
contract refuses an address or a state that the type cannot read, as `create_actor` does from outside a turn. A node
whose contract was replaced (ADR 0121) and one without the type cannot check them: an actor created there with an
address or a state its type cannot read fails every message with the cause `state`. A stop removes the actor and every
descendant, the children created in the same turn included, and purges their mailboxes, the turn's own sends to them
included. A turn running on a removed descendant loses its lease and commits nothing.

A message to an absent instance of a type with a [first state](#first-state) creates it, in the transaction that
accepts the message (ADR 0118): from outside in the enqueue, after the check of a repeated id, also for an operator's
retry; from a turn in its commit, where a send to an instance that is not there after the deletes counts as an
independent create of the first state, unless the turn creates the instance itself. So a turn that deletes such an actor
and sends to it starts a new life, a pause by the turn applies to the created actor, and a rejected commit creates
nothing. The new instance has no parent, no pin and no labels. Transactions that race to create one instance take turns:
one creates it, the others find it. A message refused for its id, type name, payload or delivery time creates nothing,
and a notification never creates: one for a watcher that is gone is dropped. Because the message may create the actor, a
node that hosts such a type with the registered contract refuses an address its ref cannot read, for a send from outside
(`ActorApiError::Invalid` of a typed call, `OpError::Invalid` of a raw one) and for `turn.send_raw` and `send_to`
(`TurnError::Invalid`); one whose contract was replaced does not check it (ADR 0121). The first state is always that of
the registered contract.

A turn controls other actors with the calls an operator has from outside (ADR 0024): `turn.pause`, `resume`, `purge`
and `delete`, with a typed ref, and `pause_at`, `resume_at`, `purge_at` and `delete_at`, with an address. Each means
what the same call from outside a turn means: a pause stops new turns and lets a running one finish, a purge ends every
pending message `purged` except one that is being handled, and a delete removes the actor, its mailbox and its
descendants, voids a turn running on one of them (it commits nothing, and its message ends `purged`) and tells their
watchers, with the turn's actor as `by`. No effect writes another actor's state. An effect on an actor that does not
exist does nothing and does not fail the commit, as an actor can stop itself at any moment; a send to an absent actor
of a type without a first state still rejects it. A turn may control any actor, not only the ones it created. It may
pause, resume and purge its own actor (a purge leaves the turn's own message), but not delete it (`TurnError::Invalid`
at the call; it stops itself), and a delete of one of its ancestors rejects the commit.

Deletes come before creates, so a turn restarts an actor with a delete and a create: the old actor, its mailbox and its
descendants go, and a new one is created; an actor that is not there is only created, and nothing is removed. A parent
restarts its child with `create_child`; a restart by another actor with `create` leaves the new actor without a parent.
Creates come before purges, pauses and resumes, and those before sends, so a turn can create an actor that starts
paused, or empty a mailbox and put a first message into it. Calls of one turn on one actor have one result: the same
effect twice is applied once, of a pause and a resume the last call stands, and a delete after a create of the same
actor fails at the call. A turn that creates an actor Y and deletes an actor of which Y is a descendant ends with a new
Y, in either order of the calls: the old Y goes with the tree. When one commit removes an actor for more than one
reason, an actor the turn names in a delete reads `deleted`, the turn's own actor `stopped`, and every other `parent`;
a watcher the commit removes gets nothing, also when the commit creates it again.

A watch is set and removed by the turn of its watcher (`turn.watch`, `turn.unwatch`, applied before the creates and
sends, in the order of the calls) or from outside, where the watcher must exist (ADR 0023). The commit checks each
`watch_existing` target where it applies the watches, in the order of the calls, before its deletes and creates; on
PostgreSQL the target's row is in the commit's ordered `FOR UPDATE` set, so a concurrent delete is seen either before
the check or after the watch, and gives exactly one `Stopped` (ADR 0063). When a message ends
`failed`, the same transaction puts a `Failed` into the mailbox of every watcher of the actor's address, of a prefix of
its type and of `*`; when a turn stops its actor, or a delete from outside or by a turn removes one, a `Stopped` goes
to every watcher of the address of each removed actor, as a type target tells of failures only. A rescheduled, done or
cancelled message tells nobody, and neither does a notification that fails, so two actors that watch each other cannot
loop. A watcher that does not exist, or that the same event removes, gets nothing; a notification never fails the
commit of the watched actor. The notifications of one event are written in the order of the actor they are about and
then of the watcher.

| Situation | Message outcome | Effects |
| --- | --- | --- |
| Handler returns `Ok` | `done` | Applied atomically |
| Handler returns `Err` or panics, retry policy with attempts left, failure not permanent | None; the same message returns to pending after the backoff, `failures` + 1, `lastError` set | None |
| Handler fails (no retry left, or permanent), or state cannot be decoded | `failed`, error recorded | None |
| Message cannot be decoded (unknown type name, payload that does not fit) | `failed`, reason recorded, never retried | None |
| Handler returns, but its new state cannot be encoded (`State cannot be encoded: …`), or cannot be stored: it is JSON `null`, holds a NUL character, or is nested deeper than 64 levels (`State cannot be stored: …`, ADR 0029) | `failed`, error recorded, never retried | None |
| Commit rejected: a send targets an absent instance (also one the turn deletes and does not create) of a type without a first state, a child create names an actor that exists with another parent or none, or a delete names an ancestor of the turn's actor | `failed`, reason recorded | None |
| Turn exceeds its maximum duration and is cut off | As a failing handler: retried by the policy, else `failed` (`timeout`) | None |
| Handler returned, but only after its maximum duration (blocking code) | `failed` (`timeout`), never retried | None |
| Node dies or loses the lease before commit, or its commit does not get through | None; message stays pending, and the claim that replaces the lease counts a lost claim | None |
| Node stops in good order before the handler ended, or the answer of a claim arrives after its lease deadline (nothing runs then) | None; the lease is released, the message stays pending and the claim is not lost | None |
| A node claims a message with as many lost claims as its claim limit (ADR 0025) | `failed` (`claim limit: <n> lost claims`), no handler runs, the retry policy is not asked | None |
| Turn stops its instance | `done` for the turn's message; `purged` for the other pending messages of the instance and of its descendants | Applied, then the instance and its descendants are removed |
| Instance deleted, from outside or by another actor's turn, or an ancestor of it deleted or stopped | `purged` for all still-pending messages, including one being handled; a turn running on it commits nothing, and a create afterwards starts a new instance | — |
| Another actor's turn purges the instance | `purged` for every pending message except one being handled | — |
| Admin cancels a pending message | `cancelled` | — |
| Admin cancels a running turn, before its handler ended | `cancelled` at the owning node's next heartbeat, no retry; the mailbox moves on. A handler stops at its next `.await`; blocking code runs until it returns, and the commit is then `cancelled` rather than done (an observer is told `cancelled`). A request after the handler ended is ignored (G6) | None |
| Admin purges a mailbox | `purged` for every pending message except one being handled | — |

Every row that ends a message `failed` tells the actor's watchers with a `Failed`, unless the message is itself a
notification; every row that removes actors tells the watchers of each removed actor with a `Stopped`.

Every `failed` has exactly one cause, which its `Failed` holds (ADR 0028). The node decides it where it decides that the
message fails, and hands it to the store with the commit; the outcome and an observer get the error only:

| Way of failing | Cause |
| --- | --- |
| The handler returned an error or panicked, and no retry is left | `handler` |
| The same, but the store could not schedule the retry | `handler` |
| The handler returned an error that is not permanent and whose chain of causes holds a `TurnError::Store` or a `StoreError` | `node` |
| A read of the store the node needed failed, or a panic outside the handler | `node` |
| The handler refused the message for good, whatever its error holds | `refused` |
| The turn ran past its maximum duration, whatever the handler did | `timeout` |
| The message cannot be decoded | `message` |
| The state or the address cannot be read by the type | `state` |
| The handler returned a new state that cannot be stored (it does not encode, it is `null`, it holds a NUL character, or it is nested deeper than 64 levels) | `handler` |
| The effects of the turn were refused, or its commit was rejected or refused | `commit` |
| The claim limit | `claim-limit` |

`node` keeps a failure of the store apart from `handler`: every `send_raw` and `create_raw` reads the registry, and a
handler that passes such an error on would otherwise look like a handler that failed.

**A retry by an operator** sends a copy of a failed or cancelled message, by id, in bulk or of a failed flow run (ADR
0015 and 0134). The copy keeps the target, the sender, the type, the payload, the correlation id, the headers, the retry
policy and the retention. It gets a new id and names the original in `causedBy`. The core reads all of it from the
outcome of the original: no request names a sender, and the copy of a message without one has none.

**The marks of a failure** ([ADR 0135](adr/0135-dismiss-failures-and-retry-by-the-list.md)). The transaction that accepts
a copy writes its id to `retriedBy` of the original. So does the commit of a redrive, when its send repeats a failed
message. A dismissal writes `dismissedAt` and deletes nothing. A failure without a mark is open. `bulk_retry` and
`bulk_dismiss` take ids or an `OutcomesQuery` over the open failures, page by page in the order of the list, at most 1000
per call. A retry with a query checks both marks again in the transaction that sends, under the lock of the target, so
two of them send one copy. A retry by id looks at no mark. A retry and a dismissal at the same moment can both apply.

### Replace a state

Next to a turn, an operator can write the state of an actor: `PUT /actors/{type}/{key}/state` with `state` and
`expectedVersion` ([ADR 0143](adr/0143-an-operator-replaces-a-state.md)). It repairs a state that no longer decodes. The
state is checked as that of a create. Then one transaction, under the lock of the actor's row, does this:

1. An actor that does not exist is `404 no-such-instance`.
2. An unexpired lease is `409 turn-running`. A turn that runs is never overruled.
3. A version other than `expectedVersion` is `409 state-version-changed`.
4. The state is written and `version` goes up by 1. A lease that ran out is cleared, and the pending message of that
   lease gets `lostClaims` + 1. The turn that held it can no longer commit or renew (S5).

A refusal changes nothing. The mailbox, children, parent, labels, pin, pause and `lastTurnAt` stay. Change hints and
projections see the new state like one from a commit.

### Act on many actors

`POST /actors/bulk-pause`, `/bulk-resume` and `/bulk-delete` do to at most 1000 actors what the routes of one actor do
([ADR 0144](adr/0144-bulk-actions-on-actors.md)). The body has `addresses`, or a filter of `prefix`, `labels` or both
with the meaning of `GET /actors`. One that is empty or `null`, both and neither are a `400`.

- A pause or a resume is one transaction. It takes the actors without the wanted flag, in the order of their addresses,
  and locks them in that order. More than 100 of them send one `resync` in place of their hints. The resume wakes the
  nodes.
- A delete is one transaction per actor, with its descendants, which go also when they do not match the filter. A
  descendant that went with its ancestor is not counted. The call stops after 5 seconds, once it deleted one. It reads
  the filter once, at its start. When the store fails, the detail of the problem names the actor at which the call stopped
  and how many went.
- `more` says that a repeat finds more.

### How the runtime maps to tokio

Each claimed turn is a task. It checks the claim limit first (a message at the limit is committed `failed` and only
then are the observers told its start and its end), calls `turn_started` of each observer, and spawns three children:
*work* (load, the handler under `tokio::time::timeout`, checks), *keeper* (heartbeat at a third of the TTL, plus a
watchdog on the local lease deadline; it aborts *work* when the lease is lost) and *overtime* (warns about handlers that
do not yield). The observers' values are told the outcome after a commit succeeded, or dropped; their methods are plain
functions that run on the turn task, and a panic in one is caught and logged. The turn task awaits *work* and
then commits while the keeper keeps renewing. Cancellation is tokio's: an aborted future stops at its next `.await`, so
a handler blocked in synchronous code keeps its turn until it returns. Blocking work belongs in `spawn_blocking`. A cancelled turn (node stop after the grace period,
or a dropped `run_due_turns` future) aborts *work*, waits for it to stop, and releases its lease only if the handler
had not ended. A claim the store answers after its caller is gone is released, never left to expire, and so is a
claim whose answer arrives after its local lease deadline: nothing runs under it, and it is not a lost claim. A claim
that arrives with less than one heartbeat of its lease left runs, and its keeper renews it at once.

An admin cancel of a running turn is recorded by the store as the turn's epoch and read by the keeper at its next
renewal, so it takes up to one heartbeat. The keeper aborts *work*, waits for it to stop and commits `cancelled` itself,
fenced by its epoch, so G1 and G3 hold and no other node runs the message meanwhile. Whether the cancel request or the
handler's end came first is decided once, by one atomic flag: a request that lost is ignored and the turn commits
normally. No request can reach a later turn, because each stores the epoch it was for. A lease ends only with its turn
or with its actor: no operation takes it away from a running turn (ADR 0015), and a delete, from outside or by a turn,
ends it with the actor, whose message ends `purged` and is never handled again (ADR 0024).

### Leases outside the node

An executor outside the system takes turns through three operations of `ActorSystem` (ADR 0037), not through the
store: `lease_turns(owner, types, limit)`, `renew_turn(actor, epoch)` and `release_turn(actor, epoch)`. The serving
system needs no handler and may be unstarted. `lease_turns` takes 1–100 type names, each with the contract hash the
executor was built with, and claims 1–100 turns for `owner`, an id of at most 200 characters with no NUL. One read of
the registry compares every hash first, and the first type in name order that is absent or registered with another
hash refuses the request with nothing claimed. The claim checks the registered hash again itself (ADR 0100), so an
executor whose type a newer version replaced gets `contractMismatch` and leases nothing of it; a claim already running
when a replace commits may still admit one round on PostgreSQL, as its statement's snapshot started before. The claim
uses the serving system's `lease_ttl` and claim limit and records `owner` as lease
owner: the turn shows in the running turns under that id, with no node row and no count in the local concurrency.
The requested `owner` also filters pins, never the serving system's node id; it needs no node row.
Each accepted `lease_turns` records `owner` and its type names in the display-only `workers` table
([ADR 0084](adr/0084-a-worker-list-from-lease-requests.md)), after the claim, also for an empty batch, at most once per
10 s per serving system, in store time and in a task of its own. A refused request records nothing, and a failed write
never fails the lease. `ActorSystem::workers` lists the rows with the node status rule from `last_seen`, except that a
worker holding a valid lease is `alive`. Rows last seen more than a day ago go, unless the worker holds a lease.
Leases, renewals, sweeps, node liveness, node-down alerts and placement never read the table.
A lease request may say what the worker is in `about` ([ADR 0139](adr/0139-what-a-worker-is.md)): label, host name,
runtime, versions and concurrency, each optional. A value out of bounds refuses the request. The write of the row
replaces the earlier one, also by nothing. `ActorSystem::worker` is one worker with its running turns.
A `TurnLease` is the claim (actor, epoch, message, state, version, store times) plus the TTL the store was asked for.

- **Admission.** A message at the serving system's claim limit is never handed out: one fenced commit fails it, as a
  local node does, without a handler or the retry policy, concurrently for the batch. The notifications of its watchers
  are stored atomically with that commit, so they are there also when its acknowledgement is lost; only the observers
  wait until the commit is confirmed. Any other result, an uncertain one included, is released. The local executor
  keeps its own commit retries.
- **Deadlines.** The executor's deadline is its monotonic time when it sent the request plus the returned TTL, less
  `min(ttl / 10, 1 s)`; store times do not synchronise clocks. `lease_turns` applies the same rule to its own request
  and checks it after the claim and again after the claim limit's commits; a batch past it is not handed out.
- **Guard.** Claims stay in a guard until they are returned. A dropped future (also while the claim is in its own
  task), a system seen stopping after the claim, or a deadline that passed gives every claim not handed out one release
  attempt in the background, best effort: a closed store or an ended runtime leaves the lease to expire, and the claim
  that replaces it counts it lost. Once returned, the caller owns each lease; dropping a `TurnLease` does nothing, and
  a lost response leaves its leases to expire. No receipt is stored.
- **Renew and release.** The actor and the epoch name the lease, on any system of the store; no owner is checked, as
  these are trusted operations, not an authorization boundary. A renewal with another system's TTL keeps the later
  expiry, so a peer with a shorter TTL cannot end a lease whose holder still follows its earlier confirmed deadline,
  also when the renewal's answer is lost. It reports an operator's cancel request and ends nothing. A release leaves
  the message pending with no lost claim; repeating it, or a stale epoch, changes nothing. The holder stops its work
  before it releases and never releases a turn whose handler ended (G6). Both work after the lease ran out while no
  claim replaced it, which does not let an executor run past its deadline.
- **Life cycle.** `lease_turns` and `renew_turn` check the `NodeConfig` (`OpError::Start`) without validating or
  registering hosted types; `lease_turns` refuses a stopping or stopped system (`StoreError::Unavailable`) before the
  store, after the claim and before it hands out; renew and release work in every state. A stop does not wait for or
  release remote leases.

`complete_turn(actor, epoch, message_id, report)` ends a leased turn with what its handler did (ADR 0038), through any
system of the store, also an unstarted or stopped one or one with an invalid configuration, while the store is open.
The report is `Returned { state, effects }` (state `Unchanged`, `Set(value)` or `Stop`; effects the finished buffer of
watches, creates, sends, cancels and controls, after the executor applied `Turn`'s buffering rules),
`Failed(TurnFailure { cause, retryable, reason, default_retry })` or `Cancelled`. It never names an outcome, a sender or
an event id: the serving system derives them, with the policy the local executor uses.

- **Policy.** Only `handler`, `node` and `timeout` failures may be retryable; `refused`, `message`, `state` and `commit`
  only not, and `claim-limit` never: any other combination is `OpError::Invalid` before the store. A retryable failure
  reads the message once; when it is pending or running for the actor, its policy and `failures + 1` decide between a
  reschedule after the capped backoff and `failed`, as for a local turn. For a message without a policy it is
  `default_retry`, the policy of the actor's type, which the serving system may not know (ADR 0119): the executor sends
  it when that asks for more than one run. The read is not atomic with the commit: while the epoch is held nothing else
  changes them, and the epoch fences the commit. A failed read returns the store's error with nothing committed. Every
  send gets the actor as sender and the message as cause and keeps the executor's id; each call draws a new event id.
  Only a send that names in `retry_of` the failed message it repeats gets the sender of that message: the serving system
  reads it before the commit, and takes its sender when it ended `failed` with the same target, type and payload
  (ADR 0134). The commit then also marks that message as retried, with the id of the new one (ADR 0135). The local
  executor does the same.
  Reasons get NUL replaced; a reschedule's error is cut to 1,000 characters.
- **Validation.** A returned create with an out-of-bounds pin is `OpError::Invalid` before the store, leaving the
  lease held; it is not converted to a terminal failure. Otherwise the serving system checks storage limits, not types:
  a send beyond the send limits or delivery bounds, or a create whose state is `null`, has a NUL or is too deep, commits
  the message `failed` without effects, cause `commit`, `Commit refused: …`; a new own state that cannot be stored does
  the same with cause `handler`, `State cannot be stored: …`. One check reads the registry: a report that sets a watch
  for an actor whose registered type takes no `Failed` or no `Stopped` fails like a send beyond the limits, as the actor
  would fail at its first notification. A type that is gone or cannot be read passes. These derived failures commit in
  the same call. It compiles no schema, decodes no state and ignores the types it hosts: the other registry lookups,
  type and state checks, the schemas of `Failed` and `Stopped`, observer headers and the buffering rules stay the
  executor's duty. The store's own checks (the claimed message, a self-cancel, child and
  control conflicts, targets, ids, ancestors) still refuse a commit, some before the epoch is looked at.
- **One attempt.** Each call makes one commit attempt. `Completed` returns the outcome, the cause of a failure, the
  version (before removal for a stop), the sent envelopes and the cancelled ids, and wakes the local dispatch loop;
  `LeaseLost` answers a stale, released, completed or deleted epoch, and also a report repeated after its commit
  applied, so it proves nothing. A commit the store rejects or refuses returns `Rejected` with the failure the local
  executor would commit instead (a refused reschedule keeps the handler's cause and reason with the refusal appended),
  and commits nothing: the executor submits `Failed` with it next and never its original effects again, so a lost
  answer cannot let a peer re-evaluate effects whose rejection the executor already knows. A failure the store turns
  down is `OpError::Invalid`. Any other error may hide an applied commit: the system wakes its loop, and the executor
  repeats its current report through any system within its deadline.
- **Duties of the executor.** It decides cancellation (`Cancelled` only when the cancel request came before the
  handler ended), keeps its conservative deadline and renews, never runs a finished handler again and never releases
  after the handler ended (G6), and ends its observers only on an acknowledged `Completed`. The serving system never
  releases a lease and tells its own observers nothing. No receipt is stored: retention may hide the outcome and a
  reschedule leaves the message pending, so a later read of the message cannot always settle an uncertain completion.

### Workers

A `Worker` runs ordinary Rust actors through a `TurnSource` instead of a store (ADR 0039). The source is an object-safe
async trait over the core results of `register_contract`, `types` (as `list_types`: full `TypeDef`s, and whether a
registration replaces contracts, ADR 0114), `lease_turns`, `renew_turn`, `release_turn` and `complete_turn`, with
`SourceError::{Unavailable, Invalid, Fatal}`; `ActorSystem` and `Arc<T>` implement it. A source is trusted to keep the
core's fencing, unique claims, non-shortening renewal and explicit rejection, and not to retry a mutation behind the
caller's back.
The duties of a worker over HTTP that only the worker can keep are numbered W1–W12 in
[ADR 0089](adr/0089-rules-for-a-worker-over-http.md) ([table](worker-rules.md)), and `fixtures/worker.json` lists them
for ports; the referee `cicada-conformance` checks a worker against them.

- **Placement.** Leases are filtered by `WorkerConfig::worker_id`, never the server's node id. `Turn::node_id()`
  returns that worker id, or `NodeConfig::node_id` on a node. Unpinned actors remain eligible for any owner polling
  their type; a pin whose owner never polls leaves work pending, without new attempts or automatic reassignment.
- **One executor.** The worker uses the node's `TurnExecutor` with a private holder: `Store` (a node: its TTL,
  heartbeat and claim limit, its own commit and fallback path) or `Source`. The work task ends in a `TurnReport`, the
  same for both: a node derives the decision it commits, a worker completes it. Handlers, `Turn` buffering, raw sends
  and creates (the resolver reads the registry from the store or the source, each call fresh, with the parsed-contract
  cache of ADR 0036; a source error is a store error of the turn), timeouts, decode and panic handling, typed checks
  after the handler, watches, controls, observer headers and handler-phase arbitration are shared. A worker has no
  claim limit of its own.
- **Per-turn timing.** A grant's deadline is the worker's request time plus its TTL less `min(ttl / 10, 1 s)`; a TTL
  under 2 ns or a deadline the monotonic clock cannot hold is invalid metadata. The heartbeat is `max(ttl / 3, 1 ns)` of
  the latest confirmed TTL; a renewal keeps the later deadline and, with less than a heartbeat left, the next renewal
  follows at once. Failed renewals are retried after `min(heartbeat / 4, 1 s)`. The watchdog stays independent of
  renewal calls. A worker's lease guard is strict: an extension is accepted, and a completion started, only while the
  confirmed deadline has not passed, checked under one lock, so a renewal ready with the watchdog cannot revive it.
- **Completion.** One current report and one budget (completion start plus the latest confirmed TTL, never reset).
  `Unavailable` is retried with the same report (50 ms doubling to 2 s) within the budget and the lease; each call is
  raced against both and one cut off is uncertain. `Rejected` replaces the report for good with its failure (a refused
  retry of a retryable failure included); a rejection of a non-retryable failure, or one that carries a failure nobody
  may report, is a protocol error. `Completed` ends the observers with the applied outcome and sends; `LeaseLost`,
  `Invalid`, `Fatal`, a protocol error or a spent budget abandon the turn without release.
- **Capacity and dispatch.** Slots are reserved before a lease request (at most 100, the free slots, and a manual
  call's limit) and move to the turn tasks of the batch; unused ones return. The request runs in a task of its own and
  hands a guarded batch back: a batch that nobody receives, that a stop beat to the hand-off, or that fails its checks
  (count, requested types, one lease per actor, the message's target, the TTL) releases its leases best effort. A
  malformed batch is a `Fatal` lease error. Polling repeats at once after a full batch and waits `poll_interval` or a
  turn's end otherwise; there is no due-time query or listener. Manual batches cancel a child of the worker's cancel
  token when dropped, and their tasks stay tracked.
- **Life cycle.** `NodeState` again, without a node row, sweep or heartbeat. Initialization validates the settings
  and the hosted types (at most 100), reads the registry and checks every hosted contract before it registers any
  (ADR 0100), then registers each: the registered hash, or a higher version that replaces it; only success is cached.
  `start` registers without holding the lock a stop takes, then checks the state again. `stop` stops polling, waits
  `shutdown_cancel_timeout` for the loop, gives the tracked turns the grace period (in every state, so manual turns of
  a new worker too), cancels them and waits again. A cancelled worker turn keeps its keeper (so the watchdog bounds a
  `cancelled` completion) for at most `shutdown_cancel_timeout` while its work stops; work still running then is
  abandoned: no longer renewed, marked lost, never released, and its lease expires. A node stops renewing at once. A lease path that gets `ContractMismatch`, `Invalid` or `Fatal`
  records the first error and stops the worker from a task of its own; `stopped` returns it to every waiter, `None`
  after a requested stop. The worker never stops or closes its source.

**App workers over HTTP** (ADR 0042). `cicada-app`'s `worker` picks its mode before it resolves anything else:
`--store` the store, `--server` or `--context` HTTP, the two together a usage error; without them a non-blank
`CICADA_STORE` wins over `CICADA_SERVER` and `CICADA_CONTEXT`, and a token or the current context alone selects
nothing. Over HTTP it maps the id, concurrency, poll interval, longest turn and grace period (flag, variable, host's
`NodeConfig`, default) and the host's cancel timeout to a `WorkerConfig`, refuses the flags of the store and of the
lease policy, which the server owns, and reads none of their variables; it opens no store and no listener, and resolves
the server, token and headers as the operator commands do. The types and observers move into a private
`Hosting::{System, Worker}`, so one `App` feeds either builder; `on_start` and `App::task` take the node as an `Arc<dyn
ActorApi>` (ADR 0086), whose calls on actors are the trait `ActorCalls` under it; a worker over HTTP runs them after it
registered and started leasing, with an `HttpActorApi` whose `store_node()` is `None` (ADR 0088).
In `serve` and a worker on the store, tasks start after every `on_start`; an early end stops the node with an error,
and at a stop they share the node's grace period, with the store closed after both (ADR 0064). The client has no
redirects (a `307` would send a POST again), no retry of its own, a 30 s total
timeout and `ActorClient`'s 10 s turn timeout. Before the start it lists the types while the server answers
"unavailable", a second apart and no try after a minute; then `Worker::start` registers, and a failure there fails the
command. A stop calls `Worker::stop`; an error the worker recorded when it stopped by itself fails the command, also
when a stop came at the same time. The source is never stopped or closed.

All local timing uses `tokio::time`, so tests on a paused runtime (`start_paused = true`) run on virtual time: the
in-memory store reads its clock from `tokio::time::Instant` (`TokioClock`).

## Definition API

```rust
#[cicada::actor_ref(type = "sync", message = SyncMsg)] // the message family, declared once: the handler takes it
struct Sync { tenant: String }

#[cicada::message]
enum SyncMsg { Run, FetchPage { cursor: Option<String> } }

#[cicada::state]
struct SyncState { imported: u64 }

struct SyncActor { api: ApiClient }

impl Actor for SyncActor {
    type Ref = Sync;
    type State = SyncState;

    async fn handle(&self, turn: &mut Turn<Self>, msg: SyncMsg) -> HandlerResult {
        match msg {
            SyncMsg::Run => { turn.state_mut().imported = 0; turn.send_self(SyncMsg::FetchPage { cursor: None })?; }
            SyncMsg::FetchPage { cursor } => { /* … */ }
        }
        Ok(())
    }
}
```

The attributes write the trait `ActorRef` with its `TYPE` and `Message`, the derives of serde and schemars and the tag
of the message enum, all of which a host may write itself; both forms have one contract (ADR 0120).

## Crates

A linked crate has a section with its details below the table.

| Crate | Contents |
| --- | --- |
| [`cicada`](#cicada) | What a project depends on (ADR 0123): the core at its root and the other library crates as modules behind features |
| [`cicada-core`](#cicada-core) | The core: addressing, definition API, runtime, watches, store, contracts, policies, projections and the HTTP wire model |
| `cicada-macros` | The attributes `actor_ref`, `message` and `state` (ADR 0120), which `cicada-core` re-exports |
| `cicada-test` | Exports the test support of `cicada-core` (`TestActors`, clocks, `claim_and_abandon`) and `Probe`, a fake actor that records and answers; contract snapshots and state samples |
| [`cicada-axum`](#cicada-axum) | The HTTP API as axum routers |
| [`cicada-client`](#cicada-client) | Typed HTTP client (reqwest) |
| [`cicada-app`](#cicada-app) | Layer 2 (ADR 0018, ADR 0027): `App` turns a set of actor types into a binary |
| `cicada-otel` | OpenTelemetry observer (`ActorTelemetry`) |
| [`cicada-actors`](#cicada-actors) | Layer 3 (ADR 0018, ADR 0028): ready-made actors and durable flows, on the public API only |
| [`cicada-containers`](#cicada-containers) | An optional layer for applications that run containers (ADR 0056) |
| [`cicada-server`](#cicada-server) | The stock server (ADR 0108), a node for teams that write no Rust; a binary |
| [`cicada-conformance`](#cicada-conformance) | The referee of a worker over HTTP (ADR 0089), not published |
| [`cicada-sandbox`](#cicada-sandbox) | The part of the agent sandbox (ADR 0097) that runs inside the agent's container |
| [`cicada-agents`](#cicada-agents) | The agent run (ADR 0097), an optional layer on `cicada-actors`, `cicada-containers` and `cicada-sandbox` |
| `examples` | Worked examples with tests |
| `sample-service` | A runnable node (binary) on `cicada-app` with the examples, used by end-to-end tests |
| `e2e` (`cicada-e2e`) | End-to-end and fault tests: sample nodes in Docker on PostgreSQL and SQLite, driven over HTTP (`CICADA_E2E=1`) |

### `cicada`

It has no code of its own (ADR 0123). Its root is the core; `app`, `actors`, `containers`, `agents`, `client`, `axum`,
`otel` and `test` are modules, each the crate `cicada-<name>` behind the feature of that name.

- `sqlite` and `postgres` reach `cicada-app` too. `tui`, `docker`, `objects`, `objects-aws` and `objects-azure` are
  those of the app and the containers, and turn these on. `containers` turns on `actors`, and `agents` turns on
  `containers`.
- The routes of flow runs (`actors::flow_routes`) are there when `actors` and one of `app` and `axum` are on.
- `test` also turns on the core's `testing` and, with `containers`, `FakeRuntime`.

No library crate depends on it, as it holds them all. They depend on `cicada-core`, which they call `cicada`, and so do
the names `cicada::…` in this document.

### `cicada-core`

- Addressing and the definition API.
- The runtime and dispatch loop, with turn observers and the claim limit.
- Watches.
- The store: `Store` and its model; the backend trait is private.
- Contracts and schemas.
- Retry and retention policies.
- The HTTP wire model (`api`), shared by server and client.
- Projections (`projection`, ADR 0102): a node's runners and the paged reads of rows.

Behind features:

- `macros`, on by default: the attributes of `cicada-macros` at the root, `cicada::actor_ref`, `cicada::message` and
  `cicada::state` (ADR 0120). The other crates do not turn it on. They name serde and schemars through the root,
  `cicada::serde` and `cicada::schemars`.
- `sqlite`: the SQLite store (sqlx, one file, WAL, one writer).
- `postgres`: the PostgreSQL store (sqlx, `FOR UPDATE SKIP LOCKED` claims, `LISTEN/NOTIFY` wake-ups).
- `testing`: the test support (the in-memory store, clocks, `TestActors`, `claim_and_abandon`).

Its tests hold the S1–S10 conformance suite every backend runs and the randomised tests: parsers, backend comparison,
and a node simulation under injected faults.

### `cicada-axum`

- `actor_api()`, `actor_api_read()` and `actor_health()` as axum routers.
- The change hints as Server-Sent Events (`GET /changes`).
- The projections a node declares (`GET /projections`, their rows, schema and hints, and `DELETE` on the full router).
- The OpenAPI document.
- The schema check of the HTTP door (the JSON Schema validator `jsonschema`) and the sample checks.

### `cicada-client`

`send_and_wait`, `wait_outcome` and `wait_state` of `ActorClient` poll a message's status or an actor's state until it
ended, a closure answers or the time runs out, asking again while the node is unavailable. `ActorSystem` has the same
three on the store, with the same polling (`cicada::runtime::wait`). The waits only read; `send_and_wait` first makes an
ordinary send, with an id of its own, under the same deadline. They add no guarantee.
The client implements `ActorCalls` (create, send, watch, read, delete), as `ActorSystem` does, so `ensure` and
`FlowRun::start` run with either. The typed `create` and `send` of `ActorSystem`, and its `watch`, go through the same
trait: every refusal is an `ActorApiError` (`OpError::Invalid` becomes `ActorApiError::Invalid`). Only its raw calls
(`create_actor…`, `send_message…`, `set_watch`), which the HTTP layer uses, give a refusal as a value.

### `cicada-app`

It only composes `cicada`, `cicada-axum` and `cicada-client`, and builds the binary `cicada` (no hosted type, so no
`dev`, `serve` or `worker`). Features: `sqlite`, `postgres` and `tui` (the terminal UI), none on by default. A binary
made with `App` has:

- `dev`: `serve` for one developer (ADR 0114), on `127.0.0.1:8080` with the SQLite store `.cicada/dev.db` in the current
  folder. It checks no tokens, runs behind the check for web pages, reads no `CICADA_…` variable and replaces contracts
  that conflict. It binds its address before it touches the store. `--reset` deletes the store first.
- `serve`: the node and the HTTP API at the root, with a public `/ready` outside the host's router.
- `worker`: the node only, or a `Worker` over a server's HTTP API (ADR 0042).
- The operator commands, which go over HTTP through `cicada-client`, to `http://127.0.0.1:8080` and without
  `CICADA_TOKEN` when nothing names a server.
- The host's own commands (`App::command`): a `clap::Args` type and a `CommandContext` that resolves the server and
  token as the operator commands do, with the host's `default_server` and `default_token` last in place of the local
  address, so without them it fails when nothing names a server. An `Exit` error ends one with a code of its own.

Settings come from flags and `CICADA_…` variables over the host's `NodeConfig`, with the host's text after the node help
(`App::node_help`) and its default log filter (`App::log_default`). The turn log is on unless `App::quiet_turns` or
`--turn-log off` says otherwise.

### `cicada-actors`

Each ready-made actor has a fixed type name. [Durable flows](#durable-flows) are the one exception.

#### Supervisor

`cicada.supervisor` restarts a child at fault once per incident and escalates by failing a message of its own. A copy of
that message fails again only while the child is still given up (ADR 0134).

#### Dead letters

`cicada.dead-letters` is told of failures by a watch. It keeps a payload deeper than 61 levels as JSON text in
`payloadJson` (ADR 0043). A `Redrive` sends the failed message again with its sender, as long as its outcome is kept
(ADR 0134), and marks its outcome as retried (ADR 0135). `Discard` forgets one letter, `DiscardAll` those recorded
before a time or all (ADR 0129).

#### Topic

`cicada.topic` delivers to each subscriber in a turn of its own.

#### Scheduler

`cicada.scheduler` sends a stored message to a target on each slot of a `Schedule`, in a turn of its own, with the slot
in the `cicada-slot` header that `Scheduler::slot` reads.

#### Rate limiter

`cicada.rate-limiter` sends each submitted message to its target at the next free slot of a shared rate, keeping one
GCRA timestamp.

#### Debouncer

`cicada.debouncer` keeps the latest submission of a burst and sends it once the burst is quiet, at the longest wait or
on a public `Flush`.

#### Batcher

`cicada.batcher` collects items in handling order and sends them to a fixed target as one message when the batch is
full, at the longest wait or on a public `Flush`.

#### Heartbeat watch

`cicada.heartbeat-watch` sends a stored alarm to a fixed target once when no `Beat` was handled within the allowed
silence, measured from the last handled `Beat`, then waits for the next `Beat`. `Rearm` re-arms a lost timer at the
unchanged deadline.

#### Node-down monitor

`cicada.node-down` (ADR 0054) is a singleton, `cicada.node-down/_`, that reads the node table through a source of the
host and publishes a `NodeDown` to a topic for each node that went silent.

- A `Poll` of its own reads the table, at most five seconds and 1,000 rows, and the next is due ten seconds after the
  check ends.
- A row alerts when it was silent for two minutes or more at two successful samples in a row. The first sample, and one
  two minutes or more after the last successful one, alerts for nothing, as every row is old after a store outage.
- The alerts, the `startedAt` and `lastSeen` of each alerted row, and the next `Poll` are one commit. The same pair
  alerts once; a newer heartbeat or a new row can alert again.
- A failed, slow, invalid or oversized read keeps what was alerted, sets `lastProblem` and polls again.
- A topic that is gone rejects the commit and loses the timer; `Rearm` arms it again.

#### Event

`cicada.event` keeps a list of subscribed flow types and, for each publication, creates and starts one run of each in
one commit, keyed by the publication's message id.

#### Permit pool

`cicada.permits` (ADR 0058) lets at most its capacity of requests hold a permit at once.

- It queues the rest in FIFO order up to a bound and answers each `Acquire` in its commit.
- It fences each grant with a number that only goes up, and frees a delivered permit only on a `Release` of its number.
- It frees a grant whose notice was refused or found its holder gone, while one that failed for another cause, such as a
  store error, is sent again.
- A flow run acquires with a reply route (`AcquireWithReply`, ADR 0091) and gets exactly one answer (`granted`,
  `refused` or `cancelled`).
- The run's `Withdraw` (ADR 0111) is always answered in its own commit: `cancelled` for a waiting request and for one
  not in the books, whose message it also cancels in the pool's mailbox, `granted` for a holder.
- The pool watches the run, whose deletion frees what it holds.
- Each holder and waiting request has `since`, the store time of the turn that granted or queued it; one from before
  version 3 of the contract has none (ADR 0129).
- `Permits::ensure` sets a pool up at every start (a create, else a `Resize` to the given capacity).

[Pools in a flow](#pools-in-a-flow) has the steps of a flow for it.

#### Placement pool

`cicada.placement` (ADR 0067) is a pool to which nodes offer an instance, labels and places, renewed.

The state of a node:

- The pool's own self-only `Check` marks a quiet node silent. It is armed at the earliest end of a live node's silence
  and kept by time and id (an early run re-arms at the same time; `Rearm` replaces a lost one).
- Each change goes to the pool's alert target in an `Alert` turn of its own:
  - `silent`, once per silence.
  - `back`, at the next offer.
  - `conflict`, once when another instance offers under a live node's id. Its offers are then ignored and the node
    marked until it goes silent or the other instance stops for one silence time (ADR 0069).
  - `conflict` also when the node's member reports another host name in the node's row (`Duplicate`, ADR 0071), which
    marks the node with that host and gives it no new places until one silence time after the last report.
- One live node holds a resource key an offer names (ADR 0072). Another live node offering it is ignored, listed in
  `contested` and alerted once.
- A full pool ignores a new node's offer and marks itself `full` with one `full` alert per full period (ADR 0075).
- An operator drains a node (no new places, holders kept) and declares a silent node gone, which frees its places and
  tells each holder with a `gone` answer in a turn of its own.

Asks and grants:

- Work asks with needs and gets its answer in the ask's commit: `granted` (a grant number and a node: the live node with
  every need and the most free places, ties by id), `queued` or `refused` (`noNode`, `lineFull`, `poolFull`).
- The bounded line is served in order, skipping asks it cannot place now (ADR 0068).
- `Release` names its grant.
- Each holder and waiting ask has `since`, as in the permit pool (ADR 0129).
- A grant from the line is told in a `Notify` turn of its own. It is freed when that is refused or its target is gone
  (and its type has no first state), or told again after another failure.
- The pool watches each holder's and waiting ask's target with `watch_existing`, so a deleted target frees its places
  and leaves the line, once.
- A flow run asks with a reply route (`AskWithReply`, ADR 0091), gets exactly one answer (`granted`, `refused`,
  `cancelled`, or `gone` when its node is declared gone before it was told) and withdraws as from the permit pool.

`Placement::ensure` sets a pool up at every start (a create, else a `Configure` of its four settings, then a `Rearm`).

`PlacementMember` is a loop outside turns, run as an app task. It offers the node's places while the host's probe
answers (within an optional probe timeout, past which the round offers nothing), under a `NodeIdentity` kept in
`placement-identity.json` across restarts. The identity locks its folder while it lives. Each round, the member compares
its node row's host name with the one its node writes (`NodeConfig::hostname`, `ActorSystem::hostname()`).

#### Pools in a flow

A flow takes and gives back a permit or a place with fixed steps (`Step::take_permit`, `Step::take_place`,
`Step::release`, `Cleanup::give_back`), whose request ID is the request's own message id and whose messages have a retry
policy. A run that gets a grant for a request it did not make, or keeps `cancelled` for, releases it.

#### Job graph

`cicada.job-graph` (ADR 0059, ADR 0060, ADR 0061) is one actor per run of a graph of jobs given as data.

- It starts a job once every job it needs succeeded, up to an in-flight limit.
- It takes only a result for a running job's current attempt.
- It skips the dependents of a failed or cancelled job.
- It fails a job whose message failed at its watched worker or whose worker went away.
- It cancels and retries jobs.
- It reports each numbered end to a target in a turn of its own.

#### Durable flows

Durable flows (ADR 0031) are the one exception to the fixed names: a host's `Flow` names its type and is hosted by
`FlowActor`. Each run is an actor whose state holds:

- the input and the caller's reply route;
- an ordered journal (at most 1,000 `step`, `stepFailed`, `sleep`, `send`, `wait` or `signal` entries);
- a status (running, cancelling, done, cancelled, failed);
- the armed `Continue`;
- up to 2,000 kept replies;
- a cleanup journal of at most 1,000 entries (ADR 0044).

A run also executes requests, single waits and joins of up to 100 requests for all replies or the first, with optional
deadlines, and `Cancel` with cleanup (ADR 0044). Code outside steps must be deterministic, and a public `Continue`
starts or recovers a run. `FlowRun::start_child_in` starts a run as an actor's child with the actor as its caller, and
`Cleanup::cancel_flow` cancels a child run of a main request and waits for its end.

##### Executions

[Shared cases](flow-cases.md) state what one turn of a run does, for an engine in another language. The one in
TypeScript ([ADR 0108](adr/0108-a-typescript-package-in-this-repository.md)) passes them all and has the same contract.

Each execution, only by the armed `Continue`, replays the journal and runs one of these:

- One new step, whose result commits with the next `Continue`.
- One new sleep, whose saved wake time commits with a delayed `Continue`.
- One new send/request, whose optional create and message commit with its entry and the next `Continue`, enqueued once
  per committed entry and never converted again on replay.
- One new wait, which commits closed if enough replies are already kept (all listed requests, or any for a first wait)
  and otherwise parks open, with a deadline `Continue` only for a timed wait.

Each journal entry keeps the store time of the turn that saved it, or, for a wait, that closed it (`JournalEntry::at`,
read with `FlowState::at`, `selected_reply` and `open_wait`; ADR 0093).

##### Replies and deadlines

- A reply turn runs no flow code and keeps only the first eligible reply from the recorded target.
- When its request completes the open wait, closing it with the selection (all in request order, or the listed request
  accepted first), cancelling any deadline timer and arming `Continue` commit with that value, even after the deadline.
- Partial or unrelated replies keep only their values and leave the armed continuation unchanged.
- A `Continue` at or after the saved deadline with insufficient replies commits the timeout with any partial all
  selection and the next `Continue` before later flow code runs.
- Mailbox order decides the race, a committed outcome never changes, and replay alone returns it.
- Timeout does not stop the target.

##### Signals

A signal comes from outside (`FlowMsg::Signal`, a name and a value; ADR 0113) and runs no flow code.

- A running or cancelling run keeps it in `signals`, in order, at most 100 of at most 64 KiB of JSON each and 1 MiB
  together, and arms a `Continue` due now in place of a deadline's when its open wait is for that name.
- A signal over a limit or to an ended run fails for good and changes nothing.
- `Step::signal` and `Step::signal_timeout`, in the main code or the cleanup, take the oldest kept signal of their name
  that decodes as the type asked for, also after the deadline, and move its value into a `signal` entry, which every
  replay returns.
- One that does not decode is dropped with a warning and its reason in `dropped` of the open entry, and the wait goes
  on.
- Several signal entries may have one name, and an ended run keeps the signals no wait took.

##### Steps

- A step runs at least once with the key `<run address>/<step id>`.
- Its error, of any error type, fails the turn while the flow's retry policy allows another attempt.
- Under a retry policy of its own (`Step::run_with`; ADR 0113) an error with an attempt left commits instead: the turn
  counts the attempt in `tries` and arms a `Continue` after that policy's pause. A panic or a killed turn still follows
  the flow's policy, and counts as an attempt.
- Every failed attempt is a line in the log: the failed turn's, or a warning of the runner when the turn commits.
- Its final error, permanent or on the last attempt, is saved as a `stepFailed` entry with the next `Continue` and
  returned to the flow by every replay without calling the closure: the flow handles it and goes on, or passes it on, as
  it is or as a cause, which ends its main code at once (ADR 0113).
- A step can ask whether its delivery may have run it before (`Step::may_have_run`): the armed `Continue` was claimed
  before, or the run holds the `rerun` mark. A re-arm replacing an armed `Continue` sets that mark, as does a turn that
  commits `tries`; other progress clears it (ADR 0092, ADR 0113).

##### Parallel steps

A parallel step (`Step::all`, up to 100 calls of one type, or `Step::both`, two of different types; ADR 0113) runs its
calls side by side in one turn, waits for all of them and commits once.

- It commits with an ordinary entry `<id>:<i>` for each call that ended, so a node that stops while one runs saves none
  and all are called again with the same keys.
- A final error of a call is saved after the results of that turn, ends the step without another attempt of any call and
  is returned, the first final one in list order.
- A panic in a call fails the turn, which drops the other calls and saves none.
- Otherwise the ended calls are saved and a `Continue` after the policy's pause calls only the others, whose attempts so
  far the run keeps in `tries`. A turn in which no call ended fails, or, under a policy of the step's own
  (`Step::all_with`, `Step::both_with`), commits the attempt alone.

##### Cancel and cleanup

- A `Cancel` to a running run runs no flow code and, in one commit, cancels the armed `Continue`, marks the run
  cancelling and arms a cleanup `Continue`. Mailbox order applies and no turn is preempted.
- The cleanup starts with the main requests that have a message of `Target::on_cancel` (ADR 0116). It sends that message
  under `{id}:cancel` to each whose reply the run lacks, then waits for the reply under `{id}:wait`, without a deadline,
  unless a closed main wait names the request. Each is a cleanup entry with a turn of its own, before `Flow::on_cancel`.
- Saved status selects `Flow::on_cancel` while cancelling, over its own journal with keys `<run address>/cancel/<id>`,
  reading the unchanged main journal through stable lookups and waiting also on main requests no closed main wait names.
  Replies then close only cleanup waits.
- Only cleanup returning `Ok` after replaying every cleanup entry marks the run cancelled in its own turn.
- A cancelling run ignores `Cancel`. Done, cancelled and failed runs ignore `Continue` and `Cancel` and refuse a
  `Signal`. They ignore a `Reply` too, except that a failed run that can be [retried](#retry-of-a-failed-run) keeps it,
  and that a pool's grant the run has no use for goes back to the pool.

##### The end of a run

- A done run keeps the output `Flow::run` returned.
- An error of the flow code that is permanent, on the last attempt of its `Continue` or the final error of a step keeps
  its text as the run's `failure`, marks the run cancelling and arms the cleanup in a turn that succeeds, and the
  cleanup then ends the run failed.
- Cleanup code that fails the same way ends it failed at once.
- Each of the two logs a warning with the run, the step and the reason, as its turn succeeds.
- Refusals, apply failures, killed turns and panics leave the run in its phase (ADR 0080).
- An ended run keeps the store time of the turn that ended it as `endedAt`, saved once and refused on a run that has not
  ended (ADR 0106).

An ended run ignores messages, with two exceptions:

- The outcome is the first: a `Start` saves its caller's reply route (one caller per run) and acts as a public
  `Continue`. The turn that ends a run with a route arms a `Continue`, and that or any later `Continue` sends the
  `FlowOutcome` (`FlowDone`, `FlowCancelled` or `FlowFailed`) in a turn of its own, so a failed send leaves the run
  ended (ADR 0081). It is sent once per end.
- The removal is the second: a flow's `keep` makes an ended run remove itself. Once its caller has the outcome (or the
  run ends without one) it sends itself a `Remove` due after the keep and saves `removesAt`, and the `Remove` stops the
  run with its children when due. A run a flow requested arms nothing (ADR 0101).

##### Retry of a failed run

A `Retry` runs a failed run again from where it failed, in a turn without flow code (ADR 0113).

- With its failure, the run keeps whether its main code failed (`mainFailed`) and the step to go back to
  (`failedStep`): the one whose error ended the main code. For an error of the flow's own it is the first failure among
  the failed steps and closed waits right before it; a wait that got a `FlowFailed` is one too. Another error of the
  code names none.
- The `Retry` cuts the main journal at that step, or keeps all of it, and so drops only failed steps and waits. It
  clears the failure, the end and the removal, counts `retries` and arms a `Continue`. The step is called again with its
  key and all its attempts, and `may_have_run` is true.
- The replies of a dropped wait stay in `replies`, and the signal it took goes back to `signals`, before the later ones.
- A run refuses it for good, unchanged, when it has not failed, when it was cancelled, when its main code saved anything
  but a failed step or a wait after its `failedStep`, when its cleanup saved an entry, and when it would keep more than
  100 signals. Without a `failedStep` nothing is cut, and the code runs again over the whole journal.
- The outcome goes to the caller again at the new end. An actor gets a second message; a flow, whose wait is decided,
  ignores it.
- A run that the flow requested and that failed runs again with it, unless a closed wait that stays has its failure. The
  `Retry` marks its reply (`retry`). The turn whose replay reaches the marked request sends the create and the `Start`
  again, with the saved request id, then a `Retry`, and drops the reply.
- A run does not refuse a `Retry` from the flow that requested it. A failed one goes on, or sends `FlowFailed` with the
  reason why it cannot; a running or cancelling one has its end to come; a done or cancelled one sends its outcome
  again. One that was deleted is created again and starts at its first step.

##### Handles and the projection of runs

`FlowHandle`, which `FlowRun::start` returns to code outside a turn, reads the run's state through `ActorCalls`, at once
and then after 50 ms doubled up to 1 s, until the run ended or the caller's time ran out. After its own `retry` it takes
the failure it retried, told by its `retries` and `endedAt`, as not ended yet. Over HTTP it reads the run through the
flow routes, and through `GET /actors/{type}/{key}` from a server without them.

`flow_routes`, behind the feature `http`, are the routes of flow runs (ADR 0122): `PUT` and `GET /flows/{type}/{key}`
and `POST …/signals`, `…/cancel` and `…/retry`. They serve every registered type whose contract takes a `Continue` and
whose state has an `input` and a `journal`; any other is `404 no-such-type`. They create the actor, send it its messages
and read its state, so no node needs the flow's Rust type. A start checks the whole first state against the registered
contract. On a run that exists it changes nothing, except when no turn began the run and none is to come: a start that
was cut off between its two commits, or a first message that failed or was removed. It then does what a retry of a stuck
run does. A read waits at most 60 s, polls as
above, holds nothing of the store between reads, and answers `200` with the run as it is when the time is over or the
node stops. A signal to an ended run and a retry that the flow would refuse are `409 flow-run-conflict`. `flow_routes`
returns an `ApiRoutes`, so its document becomes part of the node's (ADR 0125).

A turn that fails for good writes no state, so a run whose code panicked still says `running`. The routes say that it is
`stuck` (ADR 0133): it has not ended, its mailbox holds no `Continue`, no `Start` and, while it is `running`, no
`Cancel`, and it is not in a wait without a deadline. The newest outcome of a `Continue` to the run gives the reason, the
error and the time; for a run that no turn began it is that of its `Start`, or else of its `Continue`. The store reads
this for a whole page of runs in one statement, by the run's address and never by an id from its state. The verdict
counts only when that read and the state are of one version of the actor; else the run is read again. A retry of a stuck
run sends the message of that outcome again as it was, with the reply route of a `Start`, and marks the outcome with
`retried_by`; one that is marked already is a `409`. Without such an outcome it sends a new `Continue`. `include` adds
the input and the steps to the read, in a form of their own and not as the journal; a `worker` token may read them, as
it can lease the turn.

`FlowRuns` is the ready-made projection `cicada.flow-runs` (ADR 0102, ADR 0128) of the runs of every flow: it takes each
registered type whose contract accepts `Continue` and whose state has an `input` and a `journal`. One row per run has its
type, status, phase, failure, start, end (ADR 0106), open wait, parent, labels, armed message, retries, tries and why it
cannot be retried. Reads filter by type, status and phase, and the order is the creation. A state that is not a run's
gives a warning and no row. It has Cicada's `VERSION`, its row pinned in `tests/contracts`.

Three more routes of `flow_routes` read it. `GET /flows` pages through the runs, `GET /flows/stats` counts them per type
and status, and `GET /flows/types` gives each registered flow with the schema of its input, without the projection. The
first two read this node's version of the list and no other: `complete` is false until it is built, a cursor of another
version is `409 projection-version-changed`, and a version that a newer node replaced is
`409 projection-version-removed`. Without the projection they are `404 no-such-projection`, and `flow_routes` logs a
warning. A page with `endedSince` or `endedUntil` looks through at most 1000 ended runs, and one with `stuck` through at
most 1000 that have not ended, so it can be short while `next` is set. Whether a run is stuck, paused or tried again
comes from the store and not from the list, for the runs of the page.

`POST /flows/bulk-cancel` and `POST /flows/bulk-retry` (ADR 0136) do the same to many runs, for an `operator` token:
those of `runs`, or those that a filter finds in the list. The state of each run decides, and a run that the action does
not fit is skipped. The id of the message is a hash of the action, the run, its creation and its retries, so a repeat
sends nothing; when the message with that id failed, was cancelled or was purged, the hash takes the id of that outcome
too, and the run gets one new message. A stuck run gets its last message again under the mark of `retry`. A call pages
on until it acted on 1000 runs or has no row left. After 5 seconds it stops at the next run it could act on, once it
acted on one; runs that it skips do not stop it. `more` is true only when one more run could be acted on. A cancel by
filter also skips a run whose last `Cancel` failed and that took no turn since, so that a loop on `more` ends; `runs`
asks it. `endedUntil` leaves out what failed again since, so that a loop on `more` ends; without it, for stuck runs and
for `runs` it may not. `complete` is false when a filter read a list that was still being built. A cancel goes from the
oldest run to the newest and a retry the other way, so that a parent is cancelled before its children and retried after
them.

#### Shared types

- `StoredMessage`: a message an actor keeps as a type name and a payload.
- `Schedule`: interval or daily.

### `cicada-containers`

No library crate depends on it but `cicada-agents`, whose run is a container job (ADR 0097), and `cicada`, behind its
feature `containers`. The gate checks this.

#### Container runtime

The `ContainerRuntime` trait has only calls that are safe to repeat:

- Containers, networks and volumes go by name, a network removed by its exact name only while no running container is
  attached.
- Logs come in pages or followed as a stream from a cursor.
- Copies out are bounded in files, bytes kept and bytes read (a folder counts 512).
- It also has folders before start, a best-effort sweep by label and the runtime's machine.

`ContainerSpec` has secret environment kept out of `Debug`, hardening off by default and an optional OCI runtime
(`runtime`, such as gVisor's `runsc`, checked for its form by `check_runtime_name`). The other types are
`ContainerStatus` and `ContainerError`, with one retryable kind.

`DockerRuntime` is behind `docker` (bollard, no TLS; pulls with the machine's `docker login`) and `FakeRuntime` behind
`testing`.

#### Output store

`OutputStore` is a store the host provides for a container's log lines, log cursor and files, written in one guarded
write per page, with its input rules. Per log it gives the lines, the bytes and whether the log is cut.

- `FolderOutputStore`: files under a folder in a stable layout, written by one process per container, with `expire` for
  folders whose actor is gone, and `expire_except` to leave some.
- `ObjectOutputStore`, behind `objects`: on a host's `object_store` under a prefix and shared by nodes (create-only page
  objects keyed by the page before, a generation object for `remove`, files with a header of path and mode; ADR 0095).
  - It remembers each log's end per value, so an append after it and an idle `log_end` list nothing.
  - It has `expire` and `expire_except` for containers whose newest object is at least a retention's days old.
  - It runs on S3 behind `objects-aws` and on Azure Blob behind `objects-azure`.
  - `check_create_only` is for a host to call at start and writes one probe under `<prefix>/probes/` (ADR 0096).
- `MemoryOutputStore` and `check_output_store`, behind `testing`.

#### Log archiver and orphan watch

`LogArchiver` follows the log of every container labelled with a job's prefix in rounds that never wait and keeps each
page in the output store once and in order, up to a cap in lines and bytes (ADR 0110). It knows a container by its name
and the id the runtime gives (`ContainerSummary::id`), so it reads one that was made again under its name afresh. The
archiver and the container actor start each stored log with an empty page at a cursor of its own, and append lines only
after it: a late append of the old container gets `Conflict` once the store was emptied for a new one, but for the case
that ADR 0066 names. A runtime never gets that first cursor: whoever reads on from the store passes `LogEnd::read_from`.

`OrphanWatch` reports once a labelled container whose actor is missing in two rounds and removes nothing.

#### A container in one call

`ContainerActor::generic` hosts the ready-made job `cicada.container` (ADR 0116). Its request is a `Run`: an image, a
command, plain environment, folder, user, limits, a timeout and the path of the files to keep (ADR
0142). It runs any image unless `images` lists the allowed ones, checked at the create.

- `ContainerSteps::container(id, run)` on a flow's `Step` saves the request `{id}`, which creates the actor as the run's
  child under a key with a random part, and the wait `{id}:wait`. The request has `Remove` as its `Target::on_cancel`: a
  run that is cancelled or fails stops its containers before it ends. When Docker does not answer until the container's
  actor gives up, the run ends while its container may still run, and the actor keeps trying to remove it.
- `Containers::run` and `run_as`, over any `ActorCalls`, create an independent actor whose state has the goal `run`,
  arm it with `Check` and read its state until it holds the end. `run` then waits up to 10 seconds for the removal of
  the container and deletes the actor, trying again for a minute while the delete is `Unavailable`. When the container
  stays, stored outputs wait for their deletion or the delete fails, the actor stays, with a warning that names it. A
  log stored without an `output_retention` stays in the output store. `run_as` always keeps its actor.

#### Container actor

On `cicada` and `cicada-actors`, the reconciled container actor (ADR 0057, ADR 0062): one actor per container under a
host's `ContainerJob` type name.

- It adopts, starts, reads, stops and removes a container of its name only when that carries the label of its prefix.
  Otherwise it ends `notStarted`, or `missing` once its own had started, or keeps its end when only the outputs were
  left to collect.
- A message sets its goal and one armed poll at a time reconciles it. A poll whose attempts are used up, such as at the
  turn limit, ends the job `runtimeErrors` or, in a removal, arms a new one.
- The create step pulls the image, makes the container, puts its inputs in and starts it, in one turn, when all that
  before the start took less than a second. After a longer one, or when an earlier claim of the step was lost, the start
  has a turn of its own, whose poll is due at once. A `Stop` or `Remove` that was accepted before the create step
  committed is earlier in the mailbox (S6), so the actor never starts that container: it ends `stopped` and removes it.
- A turn does not see its mailbox, so a start poll that was claimed more than a second after it was due, as on a full
  node, for a paused type or after a lost claim, starts nothing: it arms the poll once more, behind what came by then,
  and that one starts the container however late it is. A stop accepted during that second wait comes after the start.
  So does one that waits behind the poll of a create step that takes less than a second, however long that poll waited.
- The start poll has the header `cicada-container-start`, `first` or `again`, and only starts a container that is still
  `Created`; anything else it leaves to a new create step. The state says nothing of it: a poll without the header, such
  as after a `Check` or from an older node, puts the inputs in again, which is safe.
- It ensures the job's own networks before the create and removes them after the container, the last container of a
  shared one removing it.
- When there is no container of its name yet, it removes what its output store has under that name before it makes one,
  or before it ends a job that was stopped first, so a job made again under its key starts with an empty store. An
  adopted container keeps its stored log, and a job can turn this off (`ContainerJob::CLEAR_STORE`), as the agent
  container does for the run's record.
- It copies in files of its output store (`Inputs::stored`).
- It makes a container again whose secret files never arrived, as its command never ran (ADR 0147), and gives up after 5
  starts. The runtime says so (`SECRET_FILES_LOST`) and only when it is certain; its `create` then replaces the
  container. The number of the start is in a label of the container. `DockerRuntime` knows such a container by its whole
  log since its one start, which holds a random text that only the script before the command knows. Every other end is
  final.
- Its single end, with a failure kind, goes to a target, or through a flow's reply route (ADR 0085), in the commit that
  records it. After that it removes a container that was collected or never started (`remove_on_end`, on by default). A
  log cut at its cap counts as collected when its tail is in the end.
- With an output store it first collects the rest of the log and the job's output folder in its own turns, and the end
  reports what was kept and whether the log was cut (ADR 0065 sends progress, ADR 0066 collects). The log has the same
  cap, in what is stored and in what the actor reads for it (ADR 0110). A `Remove` ends the collection, a `Stop` does
  not.

#### Container jobs over HTTP

`ContainerJobs` is the ready-made projection `cicada.container-jobs` (ADR 0102, ADR 0132) of the jobs of every container
job type: it takes each registered type whose contract accepts `Start`, `Stop`, `Remove` and `Poll` and whose state has
a `request` and a `phase`. One row per job has its type, key, status, container name, exit code, creation, start, end,
whether it was removed, parent and labels. The status joins the phase, the goal and the end in one word. Reads filter
by type and status, and the order is the creation. A poll that changes nothing else writes no row. A state that is not a
job's gives a warning and no row. `ContainerState` keeps the container's name from the first step on, the time its start
was seen and the time its end was recorded.

`ContainerRoutes`, behind the feature `http`, gives six routes for `App::routes` (an `ApiRoutes`, ADR 0125), over the
bodies of `cicada_core::api::containers`:

- `GET /containers` pages through the list, with the rules of `GET /flows` for versions and cursors.
- `GET /containers/{type}/{key}` reads the actor, asks the runtime whether the container of its name has the label of
  its prefix, and asks the output store for the end of its log. Each has 2 s, and one that fails or does not answer
  counts as one that has nothing. So the answer says whether this node reads the log live, from the store, from the tail
  in the end, or not at all. How the job ended decides what is asked, as an older job of the key can have left a
  container and a log under the name: neither for a job that is new or never ran, or whose name another job's container
  has; only the runtime for one that ended `runtimeErrors` and has no saved start.
- `GET /containers/{type}/{key}/log` gives a page of the log, and `…/log/stream` the log as Server-Sent Events until the
  job has ended (ADR 0138). On a node whose runtime has the container it is the stored lines and then the container from
  the store's cursor; on another the store; without a stored line the tail in the end. The answer names the source. A
  position is the number of the next stored line and the runtime's cursor. A reader goes on from the cursor where the
  container is, and elsewhere from the number, so it loses and repeats no stored line when it changes nodes. The cursor
  starts one second of the log early, so that a line that is stamped a little too early is not lost; one from a `tail`
  starts at the earliest second of that tail, and the first one after the stored lines at the store's cursor. A store
  that drops lines says which with `OutputStore::keeps`, as the number counts only kept lines. A `tail` of a running
  container comes from the runtime (`logs_tail`), as the store may have stopped at its cap; one from before the
  container was made gives the log from its first line. The answer is `cut` when lines after its last one can be
  missing: at the cap, when the end of the job says that its log was not stored whole, or when the job's actor is gone.
  A page does at most 10 reads of up to 1000 lines, and in a busy second as many to find the place, and says where to go
  on; only a position from a live `tail` is searched for in the whole stored log. A runtime that does not answer is like
  one without the container. 32 streams per `ContainerRoutes` follow a container; the others, and those that read the
  store, look every 2 s. A failed read is tried again, and the sixth failure in a row ends the stream with `failed`. A
  stream ends without `end` when its node has stopped. The stored log of a job whose actor is gone is served when the
  host named its type.
- `GET /containers/{type}/{key}/files` lists the files that the output store has of the job, and `…/files/content?path=`
  gives one (ADR 0141). They need the scope `read`; a `worker` token does not reach them. The store is read with
  `OutputStore::open_file`, which gives the size and a stream, so the node does not hold the file. Every file is an
  attachment with `nosniff`; only text and plain images have a content type of their own, as the files come from a
  container and are served at the address of the node. A read that fails after the headers breaks the body off before
  its `Content-Length`. The files are found as the stored log is: also for a job whose actor is gone, and not for one
  whose name another job's container has.

No answer has the request of a job, as its environment can hold tokens; the end of one job can quote a part of it, such
as the image or a path on the host. The host names its types with their prefix,
runtime and store; the jobs of another type, such as one of a worker over HTTP, are served with the name in their state
and the routes' own runtime and store. `AgentRuns::add_containers` names the two types of agent runs.

### `cicada-server`

- One `App` with every ready-made actor of `cicada-actors` but the node-down monitor, which needs a reader on the
  store before the node is built, and with the container job `cicada.container` on `DockerRuntime::new()`. It merges
  the routes of flow runs, of container jobs and of agent runs, and keeps the lists `FlowRuns` and `ContainerJobs`. It
  creates no actor and sets no watch.
- Its own settings are variables: the images and the name prefix of the containers, and the tokens of each
  scope, with names and the words that limit one, which it hashes for `App::tokens_with`. `dev` reads those but the
  tokens.
- `CICADA_OUTPUTS` gives the container job, its routes and a `LogArchiver` one output store: a folder, or a bucket that
  `ObjectOutputStore::check_create_only` passed (ADR 0142). A node that cannot use the store that the user named does
  not start; when it cannot write to the folder of the image, it warns and keeps nothing new, but with a catalog it does
  not start there either. One task removes what is older than `CICADA_OUTPUTS_KEEP_DAYS`, at the start and then each
  hour, also when that folder takes nothing new. One address belongs to the nodes on one store. The image names its
  folder in `CICADA_IMAGE_OUTPUTS`, which counts when `CICADA_OUTPUTS` is unset, so a worker over HTTP can drop that
  folder without a word and use one of the user. Without Docker the archiver waits, and says so once. A panic of the
  client of S3 is an error of the call that it is in, and does not end the server.
- A folder of the user is shared by the node and a worker over HTTP on its machine (ADR 0148). Each container has one
  writer, the process that hosts its actor; the other one reads. Only a node removes what is old, from a folder and from
  a bucket. It leaves the containers of every job that has not ended and of every agent run that has not, from
  `ContainerJobs` and `FlowRuns`, and removes nothing while it cannot read these lists. While a container of such a run
  has no name in them yet, everything of agent runs stays, as it does in the removal before the start.
- `CICADA_AGENTS`, a `CatalogConfig` in TOML, makes it host the agent runs (ADR 0148): `AgentRuns` under the types
  `cicada.agent-run`, `cicada.agent-container` and `cicada.agent-run.door`, on the same Docker and output store, with
  `FolderSecrets` on `CICADA_AGENTS_SECRETS` and a `LogArchiver` for their containers. A catalog that cannot be used, a
  missing folder of secrets and a missing place for outputs stop the start. A secret that cannot be read is a warning.
  The routes of the runs (ADR 0149) are there without a catalog too, for the runs of a runner with the same prefix and
  place for its outputs.
- Every image may run by default, because a request can ask for no more than a plain container: `Run` has no mount, no
  network and no privilege, `outputs` is a path in the container, and a member it does not know is ignored. A test of
  the binary pins that list.

### `cicada-conformance`

- The binary `cicada-conformance` runs a worker command through scenarios against a server of its own, records every
  call and judges the rules W1–W12, with a JSON report.
- `cicada-conformance-app` is the reference worker, an `App` that hosts the conformance app and passes every rule.

### `cicada-sandbox`

It depends on no Cicada crate. The binary needs the default feature `cli`, and the door's HTTP server and client the
default feature `door`; a library user turns both off and builds the door's config types only.

#### Agent events and harnesses

It turns what an agent program does into `AgentEvent`s: one JSON object per event, a `seq` per run from 1 without gaps,
and a `kind`. A `delta` is live only and never stored, so a stored transcript has gaps in `seq` where the deltas were; a
reader keeps a kind it does not know (`EventBody::Unknown`). The transcript is the agent container's archived log ([ADR
0103](adr/0103-transcripts-are-the-archived-container-log.md)).

A `Harness` runs one agent program to its end with the prompt on stdin, emits `started` once the program runs and
`ended` last, and on Unix kills the program's whole process group when the run ends, fails or is dropped:

- `Command` runs an argv.
- `ClaudeCode` runs Claude Code, with the run file's `effort` as `--effort`, and maps its `stream-json`.

#### The runner

The binary `cicada-sandbox run` (on Unix) is the agent container's contract:

1. It reads `/in/run.json`.
2. It prepares `/work` (a detached checkout of a commit from a read-only mount). The checkout runs git in a cleared
   environment and reads no git config of the image.
3. It runs the harness, and writes each event as one JSON line of at most 15 KiB on stdout (a larger one is cut and
   marked `cut`) and every stored event whole to `/out/transcript.jsonl`.
4. It writes `/out/end.json` last, with an exit code per outcome (0 `completed`, 2 `badInput`, 3 `programFailed`, 4
   `invalidOutput`, 5 `stopped`, 6 `runnerFailed`).

Nothing the agent started runs after the program: as process 1 of the container, the runner kills every other process
before it checks `/out/result.json` against the run's schema.

When `run.json` asks for changes and the program ended by itself, the runner gives them back as one binary patch of
`/work` against the checked-out commit in `/out/changes/`, built in a fresh bare clone of the read-only mirror that runs
nothing the agent's repository configures, and kills every other process again after it; the record is in `end.json`
(ADR 0105).

`/in/run.json` may name the run's door (`url`, `token`). The runner then:

- waits for its `GET /ready` (at most 5 minutes, else `runnerFailed`);
- starts Claude Code with the door as `ANTHROPIC_BASE_URL` and the run token as `ANTHROPIC_API_KEY`, no other key
  variable (a `command` program gets none of the LLM's variables);
- points Claude Code's names `opus`, `sonnet`, `haiku` and `fable` at the first of the run's models whose ID has the
  name, else at its `model` (ADR 0150);
- sets the proxy variables to the door with the door and loopback in `NO_PROXY`;
- adds the door's `/mcp` to Claude Code's MCP config as the server `door`.

With `keepThoughts: false` in `run.json` the runner drops Claude Code's thoughts before it numbers the events, and from
the copy of the session, whose lines it links again (ADR 0150).

#### The local MCP server

`cicada-sandbox mcp` is Claude Code's local MCP server with the built-in tools `submit_result` (checks the answer
against the schema at once and writes `/out/result.json`), `report_progress` and `add_artifact`, which touch only the
run's own files.

#### The door

`cicada-sandbox door`, the third command, runs in each run's door container, a Claude Code run's or a `command` run's
with an egress profile. It reads `/in/door.json`, and with its LLM part the real key from a file beside it, listens on
an address or a name resolved once (`door:8080` in its image, so only on the run's network) and answers `GET /ready`.
With the LLM part, it serves the Anthropic messages and token-counting endpoints behind the run token; without it, only
the proxy and MCP.

##### The LLM part

It swaps in the key: as `x-api-key`, or, when `door.json`'s `keyKind` is `oauthToken`, a subscription's token as
`Authorization: Bearer` with the beta `oauth-2025-04-20` ([ADR 0107](adr/0107-a-subscription-token-at-the-door.md)). It
lets through only what the config and its own lists allow, and passes the answer through as it streams.

It counts each answer's usage and cost by the config's prices and keeps the run to its budget:

- At most 8 requests are under way at once, a request taking its place before its body is read.
- A message request is refused once the cost reaches the budget.
- The usage is written to `/out/usage.json` (`DoorUsage`) before it is ready, after each message request that starts,
  counted answer and refusal, and at its end. The last one alone has `complete: true` (ADR 0150).
- A started message request counts an estimate of its input from its body's size until its answer reports its own, so a
  door that is killed leaves the requests under way in the count.
- Each request's exchange with the upstream runs in a task of its own that holds the request's place until its answer is
  read to its end and counted, so a client that hangs up neither escapes the count nor frees a place.
- The cost is an upper bound of the bill only while the run may use no server tool.

##### The proxy

On the same listener the door is an HTTP `CONNECT` proxy for the hosts its config's `egress` lists (`EgressHost`: an
exact DNS name or `*.` and a name, a port, 443 by default, and `private`), with the run token as the password of
`Proxy-Authorization: Basic`.

- It never reads a tunnel's bytes.
- It resolves each name itself and connects only to the addresses it checked (global ones by IANA's special-purpose
  registries; RFC 1918, `100.64.0.0/10` and `fc00::/7` only with `private`).
- It refuses IP addresses, unlisted names and ports, plain HTTP and a 65th tunnel.
- It counts its tunnels and refused names. Tunnels are not priced.

##### Remote MCP servers

The door also serves MCP over streamable HTTP at `/mcp` behind the run token for the remote MCP servers its config's
`mcp` lists (`McpServer`: a name, a URL, an optional credential file and the run's tools).

- `tools/list` holds only the run's tools as `<server>__<tool>` with the server's own definition, each server asked once
  within 30 seconds.
- A `tools/call` goes to its server with the credential as `Authorization: Bearer`, in one MCP session per server, at
  most 8 at once.
- An unreachable server, a redirect, an answer over 4 MiB or a call over 120 seconds is a tool error that never holds
  the server's URL.
- It counts each tool's calls and errors.
- Plain HTTP to any host is allowed for the server `app` alone.

### `cicada-agents`

It uses `cicada-sandbox` without `cli`. The version of its types `AgentRun`, `AgentContainer` and `DoorContainer` is the
host's `Runs::VERSION` plus `AGENTS_VERSION`, 8.

#### Spec and policy

`RunSpec` is the fixed spec of one run in plain JSON, with catalog names and no secret, and its own check.

The `RunPolicy` trait checks a spec for its `Author` and resolves it (`Resolved`: the image, read-only mounts, the
checkout, every limit, the LLM section, the egress profile, the tools and the marks), refuses it with a `Refusal` of a
fixed rule, or is `Unavailable`.

#### Catalog and secrets

`Catalog` is the ready-made policy from config:

- Images, each with an optional OCI runtime set on its runs' containers.
- Mounts.
- Limits per group of authors.
- The door section: the door's image, egress network and limits.
- The LLM section, which needs the door section: upstream, key secret and its kind, priced models, default model, betas,
  budget, server tools and whether thoughts are kept.
- Egress profiles.
- MCP servers and the app's own tools, each tool with the marks the host gives it.
- The trifecta rule, which refuses a run whose parts bring private data, untrusted content and a way out together.

The door and LLM sections are both checked by the door's own rules when the catalog is made. They are carried to a
`claudeCode` run, and to a `command` run with an egress profile for its door's settings, as `ResolvedLlm`, where a
catalog without an LLM section gives a `command` run the door's settings alone. Of the priced models it has those that
the spec names, its `model` or the default and its `models`, and the door lets through only these. With `keepThoughts =
false` the runner keeps no thoughts ([ADR 0150](adr/0150-models-counts-and-thoughts-of-an-agent-run.md)).

`SecretStore` gives secrets by name, `FolderSecrets` from a folder such as `/run/secrets`.

#### The run

`AgentRun`, a flow under the host's type name (`Runs`), runs one spec:

1. It checks the spec again and saves the answer, with the run's own rules (a `claudeCode` spec needs a good LLM
   section, and a `command` spec with an egress profile good door settings) and its stored inputs. Those are files of an
   earlier run's `/out`, found by the record `/cicada/run.json` that each run writes under its outputs key and copied
   into `/in` by the container actor (ADR 0104).
2. For a run with a door it reads the key's and the MCP servers' secrets once (none for a `command` run's, whose door
   gets no tools) and saves a run token.
3. It takes a permit and a place when the host gives pools.
4. It runs the run's door (a Claude Code run's, or a `command` run's with an egress profile, without the LLM part) as
   its child before its agent. The door is a `DoorContainer`, a container job on the run's network as `door` and the
   egress network, with its config and keys as secret files.
5. It runs one agent container as its child. That is an `AgentContainer`, a container job on the run's own internal,
   isolated network, which the container actor makes before the container and removes after it. It has read-only mounts,
   the limits, all capabilities dropped and no init; its run file names the door with the run token, never the key.
6. It waits for the agent's end at most the time limit plus 90 minutes.
7. It reads `/out/end.json` and `/out/result.json` from the output store only when its listing shows them at most 64
   KiB, and checks the result again.
8. It stops the door and reads what it counted (`RunEnd`'s `llm`, `egress` and `mcp`, and the outcome `budgetExceeded`).
   `RunEnd::counts_incomplete` is set when `usage.json` is missing, cannot be read or lacks `complete`, but for a run
   that ended `notStarted` (ADR 0150).
9. It removes the container and the door, gives the pools back and answers once with a flat `RunEnd`.

It never retries. A cancel stops the container and the door, waits for their ends and removes them before the pools are
given back. A run that ends `notStarted` before it asked for its container, or whose cleanup runs before then, removes
its record as its last step (`forget`), the end naming the key when the remove fails.

The end names the door's outputs as `doorOutputs`. The spec can ask for `changes` with a checkout; `RunEnd::changes`
comes only from a trusted end, `lost` when the store lacks the patch, and the copy of `/out` has room for the patch and
`end.json` (ADR 0105).

#### Transcripts

`AgentRuns` stores its containers' logs without `delta` events (through the container actor and `archiver()`, a
`LogArchiver`), and `transcript()` reads a run's events from a `seq` (ADR 0103):

- After the end, from `/out/transcript.jsonl` (over 32 MiB from the stored log instead, which
  `Transcript::oversized_file` and the route's `notice` event say). The reader takes the file part by part from
  `OutputStore::open_file`. When that breaks off with `Unavailable`, it opens the file again and drops the events up to
  the last `seq` it gave.
- While it runs, from the store and, on a node whose runtime has the container, a follow of it, at most 32 per
  `AgentRuns`. A viewer past them asks the container for new lines every interval, and one on another node the store.
  The reader is that of the container log routes (ADR 0138), but where the run is pinned to this node or to none, a
  runtime that does not answer is a failure of the stream.

#### Agent runs over HTTP

`AgentRunRoutes` gives four routes below `/agent-runs/{type}/{key}` for `App::routes` (an `ApiRoutes`, ADR 0125), over
the bodies of `cicada_core::api::agents` (ADR 0149); `AgentRuns::routes` is those of one type. A node serves the types
that its host names, also when it hosts none of them (`runs_elsewhere`). They read the state of the run and the output
store, and never act on the runtime.

- `GET …/transcript` is the transcript as Server-Sent Events that resume from a `seq`. A node that does not host the
  type of the containers asks no runtime: it reads the stored log alone.
  Its `end` has `{"cut": true}` when the reader knows that events are missing.
- `GET …/files` lists the files of the run's agent below `/out`, and `…/files/content?path=` gives one, with the headers
  of ADR 0141. The path is relative to `/out`; one that leaves it is a `400`, so the run's record beside it is not
  reached.
- `POST …/stop` sends `Stop` to the container of the run, once the run's journal says that it asked for it, and is a
  `409` before. After a stop during the pull of the agent's image the container never starts. The run then ends on its
  usual path, with the outcome `stopped`. That end stays when the door failed by itself. A run that
  is not `running` is left as it is.
- The reads take the scope `read` or `worker`, the stop `worker`. A token that is limited to types needs the type in its
  `calls=`, and does not host it.

#### The app's own tools

`AgentRuns::tools_router` serves a host's `ToolProvider` as MCP over HTTP at `POST /agent-runs/{type}/{key}/mcp` to the
runs' doors, as the MCP server `app`, behind a secret of the host's.

`ActorTools` is a ready-made provider whose calls are messages to actors, answered through a short-lived inbox per call
(`cicada.tool-inbox`).

## HTTP contract

**One document (ADR 0125).** `GET /openapi.json` describes every described route that the node serves. A crate or a host
gives its routes as an `ApiRoutes`, a router with its OpenAPI document; the node merges the documents once, before it
starts, and drops the schemas that nothing refers to. One schema name with two contents, and one route described twice,
fail the start with that name. A plain `Router` works and is in no document. Each route states its token scopes next
to its description, as the `security` of its operation, and the token check of `serve` reads them there, for each part
on its own; a route without a description needs `operator`.

**Tokens (ADR 0087, ADR 0126).** A token has one or more scopes. `read` reaches every described `GET`, `worker` what a
worker or a program that starts work needs, `operator` every route; `read` and `worker` do not include each other.
`HEAD` takes what `GET` takes. When a request ends that is no `GET` or `HEAD` and that only `operator` reaches, the node
logs one line at `info`, target `cicada::audit`, with `token` (its name, or `unnamed`, `unknown`, `none` without auth or
`host` with the host's own; no token can have these names), `method`, `path` and `status`, never the body. A request
that the token check refuses has a line too; one that the check for web pages or a layer of the host refuses before it
has none. A request that ends without an answer, as its client went away or the handler panicked, has the status
`unanswered`, as it may have taken effect. The path is the one the client asked for, percent-encoded outside printable
ASCII and cut after 1 KiB.

**A limited token (ADR 0146).** A `worker` line may have the words `hosts=TYPE`, `hosts=PREFIX.*` and `calls=TYPE`. The
token then registers, leases and completes only types that it hosts, and creates, sends to and watches only those and
the types that it calls. A create of a flow run or a container job that it does not host holds the input or the request
and nothing that a turn saves; the results of steps need that it hosts the flow; the routes of one container job serve
only types that others host. `cicada-axum` has one table with the rule of each route, and a route that is not in it is
closed to a limited token. The token check applies the rule of a path, a handler that of a body. A refused request is
`403`. The report of a turn is checked before the store sees it: with a forbidden effect it is `rejected`, cause
`commit`, not retryable, and nothing of it applies. `ActorSystem` and the store know no limit.

**What a node is (ADR 0127).** `GET /node` is the node that answers. It reads no store, so it answers during a store
outage too. `operations` holds the ids of every operation in the node's document. `settings` are those the node writes
to its row, which `GET /nodes` shows for every node. `caller` is the `CallerView` in the extensions of the request: the
token check puts it there, with `tokens`, or with `open` and the scope `operator` on a node without auth. Without one
the answer is `host` with no scopes.

See [the HTTP guide](guide/http.md#http-api) for the endpoints and [openapi.json](openapi.json) for the OpenAPI document, with the routes of flow runs, which a host merges (ADR 0122). Durations are written as ISO-8601 strings (`PT5S`); a request may also give a short form (`5s`) or a whole number of milliseconds ([ADR 0012](adr/0012-slimmer-api-and-wire-format.md)), and the store holds ISO-8601. Instants are ISO-8601 in UTC. Errors are `application/problem+json` (RFC 9457) with `type` `urn:cicada:problem:<slug>`. The routes are an
axum `Router` that the host nests into its own router and wraps in its own authentication layers. The bodies are the
types of `cicada::api`, used by both `cicada-axum` and `cicada-client`; request envelopes decode strictly (an unknown
key is `400`). The limits of an envelope and of a value come first, on every send and create, also one from code: a
field beyond its limit, a NUL character, or a payload or a state nested deeper than 64 levels is `400`
(`ActorApiError::Invalid` from code, `OpError::Invalid` from a raw call), before the repeated id and the schema check
(ADR 0029). A payload and the state of a
create are checked against the registered JSON Schema of their message type or state on every node, whether or not it
hosts the type, and refused with `422 invalid-payload` or `422 invalid-state`; a node that hosts the type then decodes
them with serde, with the same answer, and the detail says which check refused (ADR 0026). A hosting node here is one
whose contract of the type is the registered one: after another contract replaced it, a node decodes nothing and does
not check the address, like a node without the type (ADR 0121). The check asks only whether a
value matches: a refusal by the schema names no place, is the same on every node, and nothing runs after it, not even
the decoder of a hosting node. A send that repeats the id of a message that is pending, or whose outcome is still shown,
is answered as a repeat before it is checked. The check asserts no `format`, loads nothing from outside the schema, and
does not enforce a schema that the validator cannot compile; JSON that code sends is not checked against the schema. No
view of a value written under the depth limits is deeper than 69 levels (a page of outcomes that holds a `Failed`), so a
JSON parser that allows 128 reads every one. JSON text is parsed with exact float rounding (serde_json's
`float_roundtrip`, ADR 0043): a finite float read back has its bits, except that PostgreSQL stores a negative zero as a
zero.

An HTTP create accepts optional `pinnedTo`, absent or null for unpinned, and omits it when unpinned on serialization.
The same field on a returned create of `/leases/complete` has the same rules. Pins are non-blank `NodeId`s, at most
200 characters with no NUL; invalid pins are `400`. The create response remains only `address` and `created`:
read an existing actor to see the pin it kept. Actor views always write `pinnedTo` (`null` when unpinned); new readers
accept an older server's missing field as `None`. An HTTP create, and a returned create of `/leases/complete`, also
accept optional `labels` (ADR 0098), a JSON object of name to value: absent, `null` and `{}` mean none, and an empty
map is left out on serialization, so a create without labels has the bytes of one without the field. Labels beyond their
bounds are `400`. Actor views always write `labels` after `pinnedTo`, `{}` for none; a view of an older server without
it reads as none. They also always write `lastTurnAt`, the last field
([ADR 0094](adr/0094-an-actor-keeps-the-time-of-its-last-turn.md)): the store time of the latest commit of a turn of
the actor, which is the `finishedAt` of the outcome that commit wrote (a retried attempt writes none), and `null` before
the first and for a new life. A view without it, from an older server, reads as none, so a new client cannot tell an
older server from an actor without a turn.

Actors are listed by address (`GET /actors`, `ActorSystem::list_actors`) or with their state (`GET /actors/states`,
`ActorSystem::list_actors_with_state`, ADR 0033). The second has the prefix, order, cursors and limits of the first,
and each row is the single-actor snapshot (`ActorSnapshot`, over HTTP the view of `GET /actors/{type}/{key}`). Each page
of it is one read of the store (one `SELECT` per read attempt on SQL, one lock in memory) that names its columns, so its
rows share one committed snapshot and each state comes with its own version; there is no snapshot across pages. It
returns the stored JSON without an actor or a schema, and one row that does not decode fails the page. Both take an
`ActorFilter`, a prefix and labels, all of which must match, across types, with the order, cursors and limit of a
listing without labels (ADR 0098), and `paused`, which lists the paused actors through the partial index
`actors_paused`, or the others (ADR 0137). `GET /actors` and `GET /actors/states` take `label=name=value`, repeated and
split at the first `=`, and answer with the header `Cicada-Label-Filter: applied` when they applied one; a client that
sent labels treats a `200` without it as an error, as an older server ignores the parameter. `paused=true` or `false`
works the same way, with the header `Cicada-Paused-Filter: applied`.

`GET /stats` and `ActorSystem::stats` count the actors, the paused ones, the turns with a valid lease, the pending and
the due messages and the visible failures, and of these the open ones, under a prefix
([ADR 0137](adr/0137-counts-per-type-and-the-paused-actors.md)). One read of the store groups them by the type in the
address, so a type that is no longer registered counts while something of it is stored. The totals are the sums of the
types. It reads every actor, pending message and failure under the prefix.

`GET /outcomes` and `ActorSystem::outcomes` list the retained, visible outcomes by `(finishedAt, id)`, the oldest first;
`order=desc` and `OutcomesQuery::newest_first` give the exact reverse
([ADR 0115](adr/0115-outcomes-newest-first.md)). A cursor is a place in that order and does not hold the direction, so
every page of a listing is asked for with the same `order`. Another value than `asc` or `desc` is `400`. `address` lists
the one actor at that address and `prefix` every address that starts with it; both together are `400`
([ADR 0117](adr/0117-outcomes-of-one-actor.md)). A client that sent `address` treats an answer with an outcome of
another actor as an error, as a server before 0.41.0 ignores the parameter.

An outcome shows the marks `retriedBy` and `dismissedAt`, and the `node` and `startedAt` of the turn that ended it.
`GET /outcomes` also takes `until` (not included), `handled` (`true` for an outcome with one of the marks, `false` for
one without), `correlationId`, `messageType`, `errorContains` (the text as it is) and `node`
([ADR 0130](adr/0130-find-open-failures-and-what-ran-where.md)). `GET /messages` lists the pending messages in the order
of address, delivery time and sequence, and takes `messageType`, `correlationId` and `overdue`. With `overdue=true` it
lists the first message of each actor that is due while no turn runs and the actor itself is not paused, in the order
of that time; its cursors are its own, and one of the other order is `400`. A page with a filter that has no index looks at no
more than 10,000 rows: `messageType`, `errorContains`, `node`, `handled` other than `status=failed&handled=false`, and
`overdue` with `correlationId`. When it reaches them before it is full, it ends there with a `next` after the last row
it looked at, so it may be short or empty while `next` is set. The open failures and a correlation id are read through
their own indexes. An empty text filter is `400`, and so is one that is longer than what the store keeps.
`POST /messages/bulk-retry` and `POST /messages/bulk-dismiss` take either `ids`, or `address`, `prefix`, `messageType`,
`errorContains`, `since` and `until` over the open failures. A field they do not know is `400`, so no filter is dropped.
A retry by filter stops after 5 seconds, once it sent one, with `more` when one more matches.

PostgreSQL plans the statements of every listing and count with their values each time
([ADR 0131](adr/0131-listings-are-planned-with-their-values.md)). A kept statement gets one plan for all values after
some executions, which can read the whole table for a page. The statements of a turn are kept.

`GET /changes?prefix=` (ADR 0035) serves the change hints below as Server-Sent Events on both routers: `changed` with
`{"address":"<canonical>"}` and `resync` with `{}`, no `id` or `retry` field and no replay (`Last-Event-ID` is
ignored; each request is a new subscription that starts with a `resync`), and a `keep-alive` comment after 15 seconds
without output, which says nothing about readiness. The prefix is that of the listings, read with the same query
parser. The handler subscribes and answers `200` at once, without a store query; each response holds one
subscription and no queue of its own, so a slow body lags and resyncs in the core. It is the one exception to the
`503` of a closed store: closing the store ends an open body without a final event, and a request after the close
gets an empty `200`. Stopping a node leaves the streams open, so `cicada-app` bounds them with its drain (5 s after
the node stopped, then the body is cut), and a host that mounts the routers closes the store in its shutdown future
or cancels them itself.

`GET /projections`, `GET /projections/{name}` and `GET /projections/{name}/schema` (ADR 0102) serve on both routers the
projections the serving node declares, and `404 no-such-projection` for any other name. The filters, schema and status
are that node's; the rows are those of the version reads serve (the highest complete one, any node's, or the node's own
while none is complete), and a page says its `version`. A cursor carries its version; one of a version no longer read is
`409 projection-version-changed`. `GET /projections/{name}/changes` serves on both routers the Server-Sent Events
`resync` (first) and `changed {source}`, sent by the serving node's own runner only after the rows reads serve changed,
with the framing of `GET /changes`; it ends when that runner or the node stops (at the start of the stop), is an empty
`200` while no runner runs, and `404 no-such-projection` for a name the node does not declare. `DELETE
/projections/{name}`, on the full router only, removes every stored version of a projection the serving node does not
declare in one transaction: `200 {"versions": n}`, `404 no-such-projection` when none is stored, `409
projection-declared` while the node declares it, `503` when the store is unavailable. `undeclared` in `GET /projections`
lists the stored projections that the serving node does not declare, with their versions; another node may declare them.

A contract is registered by the start of a node that hosts its type, or without hosting by
`ActorSystem::register_contract` and `PUT /types/{name}` on the full router (ADR 0036), for a type that runs elsewhere.
The second works on any system, started or not, and adds no hosted type, node row or change hint; creates and sends are
accepted at once and wait until a node that hosts the type claims them. Its body is `{state, messages}` with optional
`version` and `baseVersion` (absent: 1 and 0) and an optional `createOnSend`, the [first state](#first-state) (absent or
`null`: none), and nothing else: the name comes from the path, and the hash is computed from the name, the schemas, the
versions and the first state, never taken from the caller. The store's atomic registration decides (ADR
0100): an equal hash answers `200` with the stored type and its first descriptions; another hash whose version and
base version are none lower and at least one higher replaces the registration and answers `200` with the new type;
any other hash is `409 contract-conflict`, whose detail starts with the rule, with no replacement, even without
actors. Of two concurrent replaces the higher numbers end registered. Type views always write `version` and
`baseVersion`, and `createOnSend` only when there is one. A node's or a worker's start reads the registry and checks
every hosted type before it registers any, so one conflict registers nothing; only a concurrent start in between can
still leave part of a start registered, and that start then fails with the conflict. A node built with
`ActorSystemBuilder::replace_contracts`, as `dev` is, skips that check for its hosted types and replaces every other
contract, each with a warning (ADR 0114). This route does the same there, except for a type that the node hosts with
another contract, whose `409` says so. `GET /types` writes `replacesContracts: true` on such a node and leaves the field
out on any other; a worker that reads it registers without the check, and one that ignores it refuses by itself. Before
the store, each schema must be an object or a boolean, NUL-free and at most 120 arrays and objects deep, so that the
stored contract and its views fit parsers that allow 128 levels, each message name obey the send limits, and a first
state obey the limits of a state and match the state schema (this last check is the route's, not `register_contract`'s);
otherwise `422 invalid-contract`. This bound is for schemas, apart from the 64 levels of a value, and a hosting node
keeps its own rules. Schemas are not compiled: the door's fallback for an unusable schema applies later. The route is a
trusted write behind the host's authentication. A node's resolver reuses a parsed contract only when both its hash and
its stored JSON match, so descriptions that another system replaced after a removal are read fresh.

Contract hashes are `sha256:` followed by the lowercase hexadecimal SHA-256 digest of canonical UTF-8 JSON, after
removing only schema `description` keywords, recursively under keywords that hold subschemas (ADR 0017). Names and
data called `description` remain. [Canonical JSON](adr/0047-canonical-json-and-conformance-fixtures.md) sorts object keys by
UTF-8 bytes without Unicode normalization, keeps array order and writes no insignificant whitespace. Strings escape
quote and backslash, use `\b`, `\f`, `\n`, `\r`, `\t` and lowercase `\u00xx` for other controls below U+0020;
all other characters, including slash, U+007F and U+2028, remain raw UTF-8.

Represented i64/u64 numbers print as decimal integers. Finite binary64 numbers use shortest round-tripping digits,
choosing nearest digits and ties to even: decimal exponents -5 through 15 use fixed notation with `.0` for whole
floats; others use lowercase `e`, an explicit exponent sign and no leading exponent zeroes. Negative float zero
stays `-0.0`. Parsing decides the representation: `0` stays `0`, `-0` becomes `-0.0`, `1e2` becomes `100.0`, integers
outside i64/u64 can become floats, underflow can become zero, and nonfinite overflow is refused.

The fixed [fixtures](../fixtures/canonical.json) record serde_json 1.0.151 with `preserve_order` and `float_roundtrip`,
without `arbitrary_precision`, and zmij 1.0.23. Other resolved dependencies or merged features are not certified by
these finite examples. An intentional canonical-format change requires a new ADR and a hash-compatibility plan.

Remote turns (ADR 0040) are four POST routes of the full router: `/leases` (`{owner, types: {name: hash}, limit}`),
`/leases/renew` and `/leases/release` (`{actor, epoch}`) and `/leases/complete` (`{actor, epoch, messageId, report}`),
over the core operations of [Leases outside the node](#leases-outside-the-node) on any system of the store, started or
not and hosting nothing, without sessions. The actor is a canonical address in the body, so a worker echoes it without a
path to encode. Core alternatives are `200` results tagged by `result` (`leased`, `contractMismatch`, `renewed`,
`leaseLost`, `completed`, `rejected`); a release is `204`; operation errors keep the problem mapping above (`503` for a
stopping server's lease, the store's errors as everywhere). A lease carries every field of a message (nullable ones as
`null`, counters at 0 too), its state and version, the store times and the TTL, all required and the policies decoded
strictly; responses ignore unknown envelope fields. Requests refuse unknown fields at every level, and their own parser
refuses a key repeated at any depth (also an escape of it), an empty or non-object body and anything after it, all `400`
before any operation; the byte limit and serde_json's nesting limit of 128 stay, and a value within that budget meets
the core's storage checks (a too deep new state fails the turn, `completed` with cause `handler`). `epoch`, `version`
and `seq` are exact `i64` JSON integers, durations keep nanoseconds. A completion calls the core once: no retry,
fallback commit, release or observer is added by HTTP. These routes are trusted writes: an epoch is a fence, not a
secret, so authentication covers `/leases` and its children and `PUT /types/{name}`: the host's, or the `worker` scope
of the tokens `serve` checks with `App::tokens` (ADR 0087, ADR 0090). `serve` without auth, and `dev`, answer `403`
(`urn:cicada:problem:forbidden`) on every route but `/ready` to a request that may come from a web page (ADR 0112).
`ActorClient` is a `TurnSource` over them and the type routes: one request per call (no use of `send_attempts`), each of
the four bounded by `turn_timeout` (default 10 s) through the response body, and errors classified by the HTTP status
alone (`400`/`413`/`422` invalid; `408`/`429`/`502`/`503`/`504`, transport and timeout unavailable; anything else, a
malformed body or an unknown variant fatal). A registration conflict reads the existing type once and computes the
requested hash from the schemas. Its `reqwest::Client` keeps its own redirect and retry policy, which a worker's host
disables.

## Change hints

`ActorSystem::changes(prefix)` (ADR 0034) is a best-effort stream of `ActorChange::Changed { address }` and
`ActorChange::Resync`, for a host that keeps a view of many actors: it reads a changed address again
(`get_actor`) and the whole prefix after a `Resync` (`list_actors_with_state`), and a `Resync` comes first. A hint
carries no state, version or kind of change, because a version starts again at 0 in an actor's next life.

- **What publishes.** A committed transaction that inserts an actor (a create from outside or by a turn, a child, a
  restart), writes a turn's new state (also an equal one), replaces a state for an operator (ADR 0143), pauses or
  resumes one, or removes one (a delete, a turn's delete or a stop, with every descendant). It collects each address
  once, at most 100 and 7,998 encoded bytes; beyond either, or when it cannot name its addresses from the work it does
  anyway, it publishes one `Resync`. Mailbox, lease, watch, node and sweep work publish nothing, and neither does a
  rolled-back, rejected or fenced commit. The prefix is literal, as for the listing; a `Resync` reaches every prefix. A
  commit of a turn that writes no state, such as a failed or retried attempt, publishes no hint, though it moves the
  actor's `lastTurnAt` (ADR 0094): a view kept up by hints can show an older `lastTurnAt` until it rereads the actor or
  the state listing.
- **The hub.** Each store owns one bounded broadcast (1024 items) and a source state, `Up`, `Down` or `Closed`, shared
  by its clones. One short lock orders state changes, publication and a subscription with its reading of the state. A
  stream's first and every later resync takes a fresh receiver and the state together: `Up` yields `Resync`, `Down`
  waits for `Up`, `Closed` ends it. A lagging stream, a source `Resync` and a source `Up` all start such a resync, so a
  slow reader never blocks a writer. Closing the store closes the hub; it wins over queued hints. Stopping a node does
  not touch it.
- **Memory and SQLite.** They start `Up` and publish within one `Store` and its clones, right after the commit: memory
  after its lock, SQLite after a confirmed `COMMIT`. A SQLite `COMMIT` that fails, or whose caller is cancelled once it
  was asked for, may still land; with hints collected, the transaction's owned writer guard moves into a task that
  queues `ROLLBACK` behind the outstanding work, awaits it, publishes `Resync` and only then frees the writer. Without
  a running runtime no hint is promised. A separate open of the same file is not covered.
- **PostgreSQL.** A transaction adds one payload to its wake-ups on the channel `cicada_<schema>`: `@` and the
  addresses separated by one space, or `@` alone for a resync; all of them go in one `pg_notify` statement before
  `COMMIT`, so only a committed transaction is heard, and a re-run starts empty. Payloads that start with `@` belong to
  the feed: a malformed one is a resync as a whole, and wake-ups ignore them. The listener starts `Down` and turns the
  hub `Up` only after `LISTEN` succeeded, also after a reconnect (sqlx's eager reconnect is off), so no hint between a
  loss and the next `Up` goes unnoticed once the loss is seen. A `COMMIT` that fails with `54000` (a full notification
  queue) is an unavailable store.
- **Over HTTP.** `GET /changes` carries the same items as Server-Sent Events (see HTTP contract); it adds no
  coverage, order or delivery promise.

## Projections

A projection ([ADR 0102](adr/0102-projections-rows-an-app-shapes.md)) is a named, versioned function from one actor of
its source types to rows; it never takes part in a turn.

**How it finds its types** ([ADR 0124](adr/0124-projections-find-their-types-by-contract.md)). Its sources are the types
it names (`Projection::sources`) and every registered type it takes by its contract (`Projection::takes`), whoever hosts
that type. Each scan first reads the registered types and asks `takes` for each of them. A change hint of an actor of a
type that was not registered at the last scan starts a scan at once: a type is registered before any actor of it exists,
so that scan sees it. A changed or removed contract counts from the next scan, at most 60 s later. An actor of a type
that is no source any more gets no new rows: those it has stay until it is deleted. A `takes` that panics and a contract
that does not decode count as a refusal, logged once per type and contract.

**How rows are made.** Each node with a store that declares the projection runs one runner for it: scans
(`projection_lag` pages of 100, then `projection_source`, `rows`, `replace_rows` per actor) at start, after every
`Resync` of the change feed, every 60 s and when a retry fixed the last failing actor, and the change hints between
pages and while idle, one actor at a time. `rows` runs in a task of its own for at most 60 s; an actor that fails keeps
its old rows and is tried again after 1 s, doubling to 5 min. The store writes only a result of the actor's current life
(by its number, so also when a clock that stands still or steps back gives two lives one creation time) not older than
the last written, and none below a complete version, so any node may write and there is no lease. A scan that went
through all its pages with no actor failing completes the version, which removes the older ones; a node whose version is
below a complete one stops.

A write compares: when the actor has the same rows already, the store records only the version of the source. The runner
then sends no hint, if it knows that these rows were there all the time. For that it keeps in memory a hash of the last
rows it saw of up to 10,000 actors, with the version they were made from. When another node may have written other rows
in between, or it does not know, it sends one.

**What a read gives.** Reads pick the highest complete version, or the declared one while none is complete; or one
version that they ask for, complete or not. All conditions of a read hold together: values of the filter fields, a
prefix of the source's address, a range of the order, and labels and the parent of the source, which are read from
`actors` in the same statement. A count groups the rows by filter fields. PostgreSQL finds a rare value of a filter
field through its index and other pages in the order of the rows. SQLite reads every page in the order of the rows, past
those that do not match, and a count under a prefix or in a range reads only those rows.

**Hints.** A node's runner sends hints of the rows it changed in the version reads serve
(`DeclaredProjection::changes`): no table and no `NOTIFY`, so a node's hints come from what its own runner writes and
sees, with a `Resync` when a scan finds that the served version, or whether it is complete, changed. A deleted actor
sends `Changed` when its type may have rows: the type was a source at a scan of this node, or a scan found a handled
actor of it in the store (`projection_types`), which another node or an older contract left. So a type that is refused
or removed since still sends it, at the cost of one read of the actor for each of its hints. An actor of a refused type
that this node has not seen in its current life sends one `Changed` too, as its rows may have gone with an earlier life.
A type that never was a source sends none.

A removal (`ActorSystem::remove_projection`) deletes every version of a name the node does not declare; the store does
not record which nodes declare it, so another node that still does builds it again at its next scan.

## Design notes

- **Definitions are checked by the compiler.** One `handle` with an exhaustive `match` over the messages its ref
  names, which are declared once, on the ref (ADR 0003, ADR 0018). Handlers return `Result<(), HandlerError>`:
  `HandlerError::permanent` / `turn.fail(..)` refuse further retries, and a panic is caught and treated as a failure
  (`panic: …`).
- **The host owns the node.** The host builds an `ActorSystem`, calls `start` and `stop` itself, merges `actor_api()`
  into its router, and owns the store, or it hands all of that to `App` (`cicada-app`), which only composes those
  layers (ADR 0027). `actor_api()` takes the `ActorSystem` itself, so it cannot be mounted without a node.
- **Handlers run as futures on the tokio runtime.** A handler that does not yield is cut off only when it returns, and
  it holds a runtime worker thread meanwhile; when every worker is blocked, heartbeats and the dispatch loop stall too.
  Run blocking work in `spawn_blocking`. A handler still running well after its maximum turn or a lost lease is logged
  as a warning.
- **Validation at construction.** `DeadLettersActor::with_capacity(0)` returns an `Err` instead of failing node start.
  `RetryPolicy::new`, `Backoff::*`, `Keep::last`,
  `Keep::keep_for` and `Schedule::*` return `Result` too. A function of the core returns a named error of its module
  (`RetryError`, `RetentionError`, `IdError`, `MessageError`, `ContractError`, `DefinitionError`, `RequestError`) that
  implements `std::error::Error`, so `?` carries it into `anyhow` or an error of the host (ADR 0022).
- **Plain `Timestamp` and `MessageId` in state.** chrono's serde form is the contract's instant format, and both types
  have JSON Schemas, so states and messages hold them without attributes (issue 0701). `RetryPolicy` and `Retention`
  have JSON Schemas too (issue 0200).
- **Telemetry.** The OpenTelemetry SDK for Rust exports every span it drops, so the span of a turn whose observed value
  the node drops without an end is ended and exported with `cicada.outcome` = `abandoned` (issue 0600). The W3C
  propagator's empty `tracestate` is left out. A timer starts a new trace (ADR 0032): `cicada-otel` puts the propagator's
  headers on the other sends and, prefixed with `cicada-link-`, on timers; a turn takes its parent from the plain
  headers and at most one link from the prefixed ones, each through the configured propagator from an empty context.
  A link never becomes a parent, so each attempt of a timer is a root linked to its sender, unless the send set a plain
  parent itself. The prefix is a stable convention of `cicada-otel`; the core and the HTTP API treat these headers like
  any other, and links are best effort (a missing field, another propagator or the header limit leaves them out).
- **PostgreSQL settings.** Connection parameters go in the URL; no type of the SQL driver is in the public API, so a
  setting a URL cannot carry is added to `PostgresOptions` when a host needs it (ADR 0018).
  `socket_timeout` bounds the work of a transaction attempt and then its commit, each on its own (the connection is then
  closed), not every read, because sqlx has no per-read timeout.
- **A new connection that breaks.** A call on an open PostgreSQL store waits up to 10 seconds for a connection of the
  pool. When the pool opens one and it is reset or gets a garbled answer before it is ready, the call tries again up to
  3 times within that time. No statement was sent, so nothing runs twice. A wrong password or a missing database ends the
  call at once. So does a connection that breaks while a statement runs: the caller decides there. All of these are
  `StoreError::Unavailable`.
- **Closing a store.** Every `Store::close` call, on its first poll and before awaiting anything, refuses new operations,
  closes the change hub and stops new connections: PostgreSQL marks its main pool closed and aborts its listener;
  SQLite closes its reader permits. Each caller runs these idempotent steps; an unpolled future has no effect.
  Callers then serialize cleanup through a mutex that retains progress until completion. PostgreSQL joins the aborted
  listener, retaining its handle across a cancelled join, then closes the main pool and waits for borrowed connections.
  SQLite waits for and closes its writer (which a write or settle task may hold), then closes idle readers one at a time.
  A cancelled call leaves untouched connections for the next caller; a connection whose own close was cancelled is
  left to the SQL driver's cleanup, which later calls do not join. No caller returns merely because the closed flag
  is set, and no background task completes a cancelled close: call close again or drop the last store handle.
  SQLite does not wait for reads in flight; returning readers check the closed flag under the pool lock and drop their
  connections rather than refill a drained pool. Cleanup has no deadline. After runtime shutdown, remaining resources
  follow Tokio/sqlx drop rules without graceful close. The memory store closes immediately.
- **Cancelling `run_due_turns`.** Dropping its future cancels the turns like a node stop after the grace period: the
  worker is stopped first, then the lease is released only when the handler had not ended, and claims that arrive
  after the caller is gone are released.
- **Errors.** Error texts use Rust names (`max_lost_claims must be at least 1, or None for no limit`); a SQLite file
  of a newer schema is refused with `StoreError::Invalid`.

## Known limitations

A pin has no failover or liveness detection: if its owner never returns and polls the type, work waits forever.
Moving it requires deleting the actor and creating a new life. Duplicate executor ids do not ensure exclusive
machine placement; a pin neither authenticates a machine nor fences outside effects after a lost lease. The
ready-made supervisor and event protocols cannot request pins for the actors they create (ADR 0052); a flow can, with
`Target::pinned_to`.

The claim limit cannot tell the message that kills a node from the messages that ran beside it, and a node killed hard
as a matter of routine (a deploy that sends SIGKILL) loses the claims of its turns too; external side effects are
at-least-once (use `message().id` as idempotency key, also across retries); a commit rejected because of the handler's
own sends is not retryable; the client has no streaming of message status (poll `GET /messages/{id}`); change hints
are best effort, with no history or replay (also over HTTP), and do not cover a separately opened SQLite file, older
PostgreSQL nodes or SQL by hand. The Rust client reads `GET /changes` with `ActorClient::changes` and leaves
reconnection to the caller.
