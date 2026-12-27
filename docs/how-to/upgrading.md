# Upgrade Cicada

Use this procedure when changing the library version or an actor contract. Read the entries for every version you cross.


Stores apply any missing migrations in place when they open a database. Migrations are
additive, so nodes of the previous version keep working during a rolling deploy, unless a release says otherwise: a
migration that is not additive breaks the nodes of the previous version, so every old node is stopped before the first
new one starts. The changelog says so for each such release. From 0.11.0 on both stores name the columns they read, so
a later migration that only adds a column with a default can be additive: the statements of a running node of the
release before keep working while it is applied.

**Version 0.4.0 is such a release.** Its migration 2 (every actor has state, ADR 0018) gives every actor without a
state the state `{}`, makes the state column required, and removes the registrations of the types that were
stateless; an old node that writes an actor without a state fails. Stop every node of the old version, then start the
new ones, the nodes that host the formerly stateless types first. Until a node that hosts such a type starts, its
actors can be read and deleted, and messages already in a mailbox wait; a create of one and a send to one from outside
a turn are refused (over HTTP `404 no-such-type`), a retry of a failed message of one is accepted and waits, and a turn
on another node that creates one ends `failed` without a retry. The
changelog of 0.4.0 lists the steps, including the code changes.

**Version 0.6.0 is such a release.** A key is one name (ADR 0021), so key fields leave every contract and every
contract hash changes. Its migration 3 removes every registration and rewrites `%3A` to `:` in the address columns:
a `:` is an ordinary character of a name now, so `account/acme:7` is the address of the name `acme:7`. Before the
upgrade, find the old keys of two fields that become one name with the query in the changelog of 0.6.0 and delete one
actor of each pair with the old version; otherwise the migration fails and the database stays at version 2. A store
of 0.7.0 or later reports that on both stores as an invalid store that names schema version 3 and holds the database's
message, and a node stops; a store of 0.6.0 reported it as unavailable (on SQLite the store did not open), so a node
that retried an unavailable store kept retrying. Stop every
node of the old version, then start the new ones: the nodes that host a type before the nodes whose turns create
actors of it, and nodes that only send last. Until a node that hosts a type starts, that type is not registered, with
the effects described for 0.4.0 above; where two kinds of nodes create actors of each other's types, hold back the
messages that start such turns until every node is up. Upgrade `ActorClient` users together with the nodes: an old
client cannot decode the views of a new node. A prefix that holds the encoded colon itself (`x%3A` in code,
`%253A` in a URL) is written with `:`. The changelog of
0.6.0 lists the steps, including the code changes and what happens to a ref that changes its shape.

**Version 0.8.0 is such a release.** An actor may have a parent (ADR 0019), and a delete or a stop removes the actor's
descendants with it. Its migration 4 adds the column `actors.parent` and an index on it; every existing actor is
independent. A node of 0.7.0 that opens the migrated database refuses it, but one that is still running does not
notice: its deletes and stops remove one row and leave the children behind, as orphans that never go away. So stop
every node of the old version, then start the new ones. Clients of 0.7.0 keep working: they ignore the new field
`parent` of an actor's view.

**Version 0.9.0 is such a release.** A watcher is told of the failures and removals of the actors it watches, in the
transaction of the event (ADR 0023). Its migration 5 adds the table `watches` and the column `messages.notification`;
no existing message is a notification and no watch is stored. A node of 0.8.0 that opens the migrated database refuses
it, but one that is still running does not notice: a message that fails there tells no watcher, and an actor it removes
keeps its watches as a watcher. So stop every node of the old version, then start the new ones. Clients of 0.8.0 keep
working: they ignore the new field `notification` of a message's view. A host that ran `FailureWatcher` kept it until
0.14.0, which replaces it with a watch.

**Version 0.10.0 changes no schema.** A turn can pause, resume, purge and delete another actor (ADR 0024); its commit
applies those effects, and an actor on a node of 0.9.0 is paused or deleted as it would be from outside. So nodes of
0.9.0 and 0.10.0 can share a database during a rolling deploy, and clients need no upgrade.

**Version 0.11.0 is such a release.** A message counts its lost claims, and a node fails a message at its claim limit
(ADR 0025, [The claim limit](../operations.md#the-claim-limit)). Its migration 6 adds the column `messages.lost_claims`; no existing
message starts with a lost claim. A node of 0.10.0 that opens the migrated database refuses it, but one that is still
running does not notice: it counts no lost claim, so the claims it replaces escape the limit, and its statements that
read a message with `*` break on the changed table. On PostgreSQL they fail ("cached plan must not change result
type") until the connection is replaced; on SQLite the worker of the driver (sqlx) crashes on them, and the store
answers unavailable. So stop every node of the old version, then start the new ones. Clients of 0.10.0 keep working:
they ignore the new field `lostClaims` of a message's view. A node that had no `CrashLoopGuard` now has a limit of 5;
the changelog of 0.11.0 lists the code changes.

**Version 0.12.0 changes no schema.** A send and a create over HTTP are checked against the registered JSON Schema of
their type on every node (ADR 0026), so nodes of 0.11.0 and 0.12.0 can share a database; during a rolling deploy a node
of 0.11.0 still answers as before. A client gets `422 invalid-payload` or `422 invalid-state` where it got `202` or
`201` in two cases: what it sends serde accepts and the schema refuses (a field under its `#[serde(alias)]`, a form
that only a hand-written `Deserialize` takes), or it sent anything that does not match its schema to a node that does
not host the type. Before the nodes are upgraded:

1. Add `cicada_axum::assert_message_sample` and `assert_state_sample` to the tests of each type, with what the type
   serialises and with what clients send over HTTP ([The schema check](../guide/http.md#the-schema-check)).
2. A sample that fails only the schema shows a type whose schema and serde disagree. When it is a form that only some
   clients send (an alias), stop sending it. When it is what the type itself writes (a field with `#[serde(with)]` and
   no `#[schemars(with)]`), the schema is wrong and every send of the typed client would be refused; there is no switch
   to turn the check off. Making the schema right changes the contract of the type: follow
   [Changing a contract](../operations.md#changing-a-contract).

Clients need no upgrade.

**Version 0.13.0 changes no schema and no wire format.** It adds `cicada-app` (ADR 0027), so nodes of 0.12.0 and
0.13.0 can share a database. A host may move its start-up code onto `App`; nothing forces it. The command line moved
from `cicada-cli` into `cicada-app` and is still the binary `cicada`; install it with `--features tui` for the
terminal UI. A deployment of the sample service renames its variables ([Sample service](../guide/app.md#sample-service));
a node of it refuses to start while one of the old ones is set.

**Version 0.14.0 changes no schema of the store, but it changes a wire format.** A `Failed` holds its cause (ADR
0028), so the contract of every type that watches changes, and `cicada-actors` replaces `cicada-extras`, whose dead
letters get a new contract. A system without a type that watches and without dead letters can deploy it rolling: nodes
of 0.13.0 and 0.14.0 share a database, and clients need no upgrade. A system with either cannot; follow the steps:

1. **The crate.** Replace `cicada-extras` by `cicada-actors` in the manifests. `Schedule` keeps its name
   (`cicada_actors::Schedule`). Drop `FailureWatcher` and the task that ran it: a watch replaces it (step 3).
2. **A type that watches.** Its contract changes with `Failed`. A `Failed` that a node of 0.13.0 wrote has no cause, and
   a watcher of 0.14.0 cannot decode it: that message ends `failed`, and a notification that fails tells nobody. So
   first let the watchers handle the notifications in their mailboxes (`GET /stats?prefix=<type>/` shows none
   pending), then follow [Changing a contract](../operations.md#changing-a-contract) for each such type. A handler that builds a
   `Failed` by hand adds the cause.
3. **Dead letters.** Their contract changes too, and the letters of 0.13.0 are lost:
   1. Save the letters if they matter: `cicada get actor cicada.dead-letters/_ -o json`.
   2. Stop every node. While a node of 0.13.0 runs, its `FailureWatcher` creates the actor again after it is deleted.
   3. Start one node of 0.14.0 that does not host the type (`serve --types none`). Delete the actor and then the
      registration: `cicada delete actor cicada.dead-letters/_`, then `cicada delete type cicada.dead-letters`. A node
      that hosts the type refuses to start until that is done: its contract conflicts with the registered one.
   4. Start the other nodes, create the actor again (`DeadLetters::default()` with `DeadLettersState::default()`, or
      `cicada create actor cicada.dead-letters/_ --state '{}'`) and set its watch on every type: `ActorSystem::watch`, or
      `cicada create watch --target '*' --watcher cicada.dead-letters/_`.
4. **A supervisor and a topic** are new: nothing moves. Both watch, so create them only when no node of 0.13.0 is left:
   such a node writes a `Failed` without a cause. Host a supervisor on nodes that host the types of its children, so
   that a wrong entry is refused when the child starts ([Supervisor](../guide/actors.md#supervisor)).

The sample service no longer reads `FAILURE_WATCHER_INTERVAL`: a node that hosts the dead letters creates them and their
watch at the start.

**Version 0.15.0 changes no schema of the store, but it changes the contracts of some types.** A message schema holds
every definition it refers to, whatever its name, and a reference to a family that holds itself accepts any value;
[The contract of a type](../guide/core.md#the-contract-of-a-type) names the three kinds of type that are hit. The contract
hash of such a type changes, so a node of 0.15.0 that hosts it refuses to start against the registration of the
release before (`ContractConflict`). Every other type keeps its contract byte for byte: a system without a type that
is hit can deploy 0.15.0 rolling, with nodes of 0.14 and 0.15.0 on one database. Clients need no upgrade. Before any
node is deployed:

1. Raise the dependency to 0.15.0 and run the contract snapshot tests of every type (`assert_contracts_match`) against
   the snapshots of 0.14.0 (0.14.1 makes the same contracts). A snapshot that changes names a type that is hit.
2. For such a type, follow [Changing a contract](../operations.md#changing-a-contract): a versioned type name, or a stop of the world
   that stops every node that hosts it, deletes its actors and then its registration (`DELETE /types/{name}` answers
   `409` while an actor of the type exists).

A type with a newtype variant of a type whose name a reference escapes could not start before 0.15.0, so nothing of it
is registered: it registers its first contract.

**Version 0.16.0 changes no schema of the store, but it refuses values nested deeper than 64 levels** (ADR 0029,
[How deep a value can be](../guide/core.md#how-deep-a-value-can-be)). Nodes of 0.15.0 and 0.16.0 can share a database.
During a rolling deploy a node of 0.15.0 still takes a deeper value, and a client that repeats such a send to a node of
0.16.0 gets `400`, not the answer to a repeated send, as the limits come before the repeated id. Clients need no
upgrade. No check before the upgrade finds a deep value; it shows up as a refusal or a failed turn after it.

1. A host that sends or stores values deeper than 64 levels makes them shallower before the upgrade. Over HTTP a
   payload or a state of 65 to 126 levels was checked against its schema and is `400` now; from code any depth was
   taken. Mind the values that a host keeps inside its own states: a state that holds them a few levels down holds
   them a few levels less deep.
2. After the upgrade, an actor whose turns fail with `State cannot be stored: The state is nested deeper than 64
   levels` holds a state from before that is too deep. Its turns that leave the state as it is still end as before.
   Give it a shallower state from its handler, or delete it and create it again, which also drops its mailbox and its
   children and tells its watchers `Stopped` (a supervisor of it then forgets it as a child). A state deeper than 126
   levels, whose view `cicada-client` refuses, can be read with a parser that allows more, such as `curl` and `jq`.
3. The ready-made actors keep values a few levels down ([Ready-made actors](../guide/actors.md)):
   - **Dead letters** that hold a letter whose payload is deeper than 61 levels record nothing more, and a `Redrive` or
     a `Discard` of another letter fails, until that letter is discarded: send `Discard` with its `messageId`.
     Deleting and creating the actor works too, and drops all its letters.
   - **A supervisor** whose state holds a child state deeper than 61 levels or a start payload deeper than 60 fails
     every turn that writes its state. Delete it, which deletes its children too, and create it again with a shallower
     state; its `Start` starts them again.
   - **A topic** with a pending `Publish` whose payload is deeper than 62 levels fails that `Publish`, as its
     `Deliver` is refused at the call; the topic goes on with the next message.
4. An operator cannot retry a message stored before the upgrade whose payload is deeper than 64 levels (`409
   message-not-retryable`); a bulk retry skips it.

**Version 0.16.10 changes no schema and no wire format of the HTTP API.** It adds change hints (ADR 0034,
[Follow changes](../guide/core.md#follow-changes)). On PostgreSQL every transaction that changes an actor now also sends
an `@` payload on the store's channel; nodes of 0.16.9 ignore those payloads, so both versions can share a database.
Only nodes of 0.16.10 send hints, though: a host that follows changes sees the writes of an older node only at its
next `Resync`. Upgrade every node that writes, then let the followers subscribe again (or restart them), so that they
read everything once.

**Version 0.16.11 changes no schema, contract or existing route.** It adds `GET /changes` (ADR 0035), so a page that
uses it needs a server of 0.16.11; an older one answers `404`. A node that serves it still sees only the hints of
nodes of 0.16.10 or later. With a page open, `serve` may now use its whole 5 s drain on stop.

**Version 0.16.13 changes no schema, contract or route.** It adds leases for executors outside the node (ADR 0037,
[Lease turns for an executor outside the node](../guide/core.md#lease-turns-for-an-executor-outside-the-node)), and a
renewal no longer shortens a held lease. Nodes that share one `lease_ttl` see no difference, so nodes of 0.16.12 and
0.16.13 can share a database. Lease and renew through nodes of 0.16.13 only: a node of 0.16.12 still sets a renewed
lease to its own TTL, and one with a shorter TTL could end a lease a worker still holds.

**Version 0.16.14 changes no schema, contract, route or store behaviour.** It adds the completion of leased turns
(ADR 0038, [Complete a leased turn](../guide/core.md#complete-a-leased-turn)); nodes of 0.16.13 and 0.16.14 can share a
database. Complete through nodes of 0.16.14 only: an older node has no `complete_turn`.

**Version 0.16.15 changes no schema, contract, route or store behaviour.** It adds `Worker`, which runs Rust actors
through a turn source (ADR 0039, [Run actors in a worker](../guide/core.md#run-actors-in-a-worker)); a node runs its turns
as before. A worker leases, renews and completes through its source, so serve it from nodes of 0.16.14 or later.

**Version 0.16.16 changes no schema, contract, store behaviour or existing route.** It adds the four `/leases` routes
of the full API and `ActorClient` as a turn source (ADR 0040, [Run a worker over
HTTP](../guide/http.md#run-a-worker-over-http)). Point a worker over HTTP only at servers of 0.16.16 or later behind its
load balancer: an older server answers `404`, which stops the worker with a fatal error. Extend the host's
authentication to `/leases` and its children before exposing them.

**Version 0.16.17 changes no schema, contract, route or store behaviour.** `worker` of `cicada-app` can run over HTTP
(ADR 0042, [A worker over HTTP](../guide/app.md#a-worker-over-http)) with `--server`, `--context` and `--token`, which it
refused before. A worker on the store stays one: `--store`, or a non-blank `CICADA_STORE`, wins over `CICADA_SERVER`
and `CICADA_CONTEXT` set for the operator commands, and it reads neither the config file nor `CICADA_TOKEN`. Only a
worker without a store that has `CICADA_SERVER` or `CICADA_CONTEXT`, which failed before, now runs over HTTP.

**Version 0.17.0 changes no schema of the store, but it changes the contract of the dead letters** (ADR 0043). A
letter keeps a payload deeper than 61 levels as JSON text in `payloadJson` ([Dead letters](../guide/actors.md#dead-letters)),
so the contract hash of `cicada.dead-letters` and the Rust type `DeadLetter` change; a `Failed`, every other contract
and the store stay as they were. A system without dead letters can deploy 0.17.0 rolling, with nodes of 0.16 and
0.17.0 on one database. JSON text is now parsed with exact float rounding on every node of 0.17.0, which only makes a
read more exact. A system with dead letters cannot deploy rolling: a node of 0.17.0 that hosts them refuses to start
against the registration of 0.16 (`ContractConflict`), and a worker of 0.16 that leases them is refused
(`ContractMismatch`). But a start-time check does not stop a node that runs already, and a reader of 0.16 cannot
decode a letter that holds `payloadJson`. Keep the letters across a new registration in a maintenance window, with the
tested steps of [examples/src/dead_letters_upgrade.rs](../../examples/src/dead_letters_upgrade.rs) (example 16).

Which version you go to decides what you do:

- **To a version before 0.42.0, such as 0.17.0:** take every step, with the example of that version's tag. `reset`
  registers the contract of the version that the example is built with. The example of a later version leaves a
  registration against which your nodes do not start.
- **From 0.16 straight to 0.42.0 or later:** stop every node of 0.16, then start the new ones. The contract has a higher
  version there, so they start and the letters stay in place. You need the steps only when a letter has a payload deeper
  than 61 levels, which only a letter recorded before 0.16.0 can have. Then take them before you start the new nodes,
  with the example of the version you go to.

The steps:

1. **Check the shape.** The steps keep dead-letters actors that are independent (no parent), have no children and that
   no actor watches by address. Deleting another shape removes its children and sends `Stopped` to its watchers: give
   it a migration of its own. `export` checks this and stops, and so do the steps below whenever a check fails.
2. **Quiesce.** Stop the senders of the watched work and let the watched turns finish, then let every dead-letters
   mailbox drain (`GET /stats?prefix=cicada.dead-letters/` shows nothing pending, and no turn runs). A failure that
   happens while the dead letters are gone tells nobody, and no letter is written for it. If the work cannot stop,
   that gap stays: an outcome may be expired or hidden by then, and retrying the business messages is no copy of the
   letters, as it can repeat their external effects.
3. **Stop every node of 0.16**, local and remote workers too, and every hook that creates the dead letters at its start
   (the sample service does). A node of 0.16 still running would go on reading and writing the old shape.
4. **Back up the database, and export.** On a management node of the new version that hosts nothing, `export` reads
   every dead-letters actor: its state, version, pause flag and the watches it holds. Write it to a file with
   `serde_json`, never through a tool that rounds numbers, and check the file before you go on. Keep the backup until
   the end.
5. **Convert.** `convert` moves each raw payload deeper than 61 levels to `payloadJson`, keeps every letter with its
   metadata and `redrivenAs`, and runs `check`: each state must be one that `restore` can create, with no NUL
   character in a string or a key, at most 64 levels, and the state type of the new version. No address may appear
   twice in the export. A legacy payload deeper than 64 levels is kept as text; a redrive refuses it, and `Discard`
   drops it. An export that cannot be read needs a recovery from the backup.
6. **Reset.** `reset` runs `check` again and checks that the store holds exactly the exported actors at their exported
   versions; only then does it delete them, remove the registration and register the contract of the version that the
   example is built with. From here on a node of an older version that hosts the dead letters does not start.
7. **Restore.** `restore` creates each actor again at its address with its converted state, pauses the mailboxes that
   were paused, sets its watches again and compares. The actors are new instances: their version, epoch and creation
   time are new, and no lease held before is valid. Then start the nodes of the new version, the one that the example
   is built with, and resume the senders.

<!-- doctest
@@4
# async fn upgrade(store: cicada::Store) -> Result<(), Box<dyn std::error::Error>> {
@@7
# Ok(())
# }
-->
```rust,no_run
// examples/src/dead_letters_upgrade.rs
use cicada::ActorSystem;
use cicada_examples::dead_letters_upgrade::{Export, convert, export, reset, restore};

let manage = ActorSystem::builder(store).build(); // hosts nothing
std::fs::write("dead-letters.json", serde_json::to_string_pretty(&export(&manage).await?)?)?;
// … check the file and keep the backup …
let mut saved: Export = serde_json::from_str(&std::fs::read_to_string("dead-letters.json")?)?;
convert(&mut saved)?;
reset(&manage, &saved).await?;
restore(&manage, &saved).await?;
```

Clients that read the state of the dead letters with `DeadLetter` upgrade with the nodes: `payload` is a
`LetterPayload`, read with `value()`. A raw letter deeper than 61 levels in a state that is not converted still fails
every turn that writes the state; nothing repairs it by itself.

**Version 0.19.0 adds node details and schema 7** ([ADR 0048](../adr/0048-node-details.md)). `NodeConfig` gains `label`;
`NodeInfo` and `NodeView` gain `hostname`, `cicada_version` and `label`. Update struct literals and exhaustive
destructuring for the new public fields; `NodeConfig { ..NodeConfig::default() }` construction keeps working.
Migration 7 adds three nullable columns to `nodes`. Running 0.18 nodes keep working during migration, but once a
0.19 node opens the store, 0.18 binaries cannot restart or roll back against it. Start the new nodes, then replace
the old ones; old writers can leave stale display details. The HTTP fields are optional: new clients read missing
or null details as `None`, and old clients ignore added fields. Actor contracts and execution guarantees are unchanged.

**Switching a type to `create_child`.** An actor created with `turn.create` stays independent: a later `create_child`
of it by its creator does not adopt it, but fails the creator's message (the commit is rejected, and a handler cannot
test for that). So switch a parent type from `create` to `create_child` only when no parent of it is left that created
actors the old way: start its data anew, or let those parents finish first. New parents can use `create_child` from
the start.

**Order of a rolling deploy.** For an additive migration: the first node of the new version migrates the database;
from then on a node of the old version refuses to start (it does not open a schema newer than its own), while old nodes
that are already running keep working. So: start the new nodes, then stop the old ones. Do not restart an old node
after the migration (a crash-looping or rescheduled old pod will not come back), and do not roll back against a
migrated database.

**Upgrade nodes before clients.** Nodes decode request bodies strictly, so a request field a node does not know yet
is a `400`. `ActorClient` leaves absent optional fields out of request bodies (no `"retry": null`), so a new client
works against an older node as long as it does not use a newer feature. A release whose views lose a field that old
clients require, as 0.6.0 does, needs its clients upgraded together with the nodes; the changelog says so.

## Roll out a changed type

Change an actor type of your own while its nodes keep serving:

1. Raise the type's [`VERSION`](../guide/core.md#change-a-type). The new code must read every state and message that the
   old one stored.
2. Start nodes with the new code. The first start replaces the registered contract.
3. Stop the old nodes, or restart them with the new code. Do the same with workers over HTTP: one with the old contract
   gets no more turns, of any type.

Until step 3 is done, a load balancer may give a request to an old node. You need not route it: the old node takes it by
the new contract and stores it, and a new node runs it. The old node answers like this:

| Request to an old node | Its answer |
| --- | --- |
| A message or a field that only the new code knows | Accepted |
| An address that only the new code takes | Accepted |
| A message that the new code no longer has | `422 unknown-message-type` |
| Over HTTP, a value that does not match the new schema | `422`, as on every node |
| The id of a message that either node took before | The answer of a repeat; it runs once |

The old node no longer decodes what it takes, as a node without the type does not. So a value that fits the schema, or
that code sends as raw JSON, and that the new code cannot decode is accepted there and fails in its turn. On a new node
the send itself is refused.

The old node logs once, at its first create or send of the type after the change, that the registered contract is
another one than its own ([ADR 0121](../adr/0121-a-replaced-host-checks-like-a-node-without-the-type.md)).

## Upgrade to 0.43.0

**Replace a token of the stock server that has a space in it**, before you start the new server. What follows a space in
`CICADA_OPERATOR_TOKEN`, `CICADA_WORKER_TOKEN` or `CICADA_READ_TOKEN` is now read as a word that limits the token, so
the server does not start and names the variable. Tokens of `openssl rand` have no space.

**[Limit a worker token to types](../guide/app.md#limit-a-worker-token-to-types) once every node runs 0.43.0.** An older
node of your own does not start on such a line, and an older stock server answers that token with a `401`. The lines
that you have stay as they are.

**Look at `CICADA_OUTPUTS` of each `cicada-server worker --server`.** A folder there was ignored, with a warning. The
worker now keeps logs and files in it, and does not start when it cannot write there. On the machine of the node, name
the same folder as the node, which removes what is old. Else unset it, or use
[one `s3://` address](../guide/server.md#containers-in-a-process-of-their-own) for both.

**Give the node the `s3://` address of its workers.** A `worker --server` removed old logs and files from its bucket.
Now only a node does. When your node has no `CICADA_OUTPUTS`, or another one, nothing removes what is old there.

**Replace `AgentRuns::transcript_router`**, if your own host serves the transcripts of agent runs:

```rust,ignore
// Before
App::new().http(move |router, system| router.merge(runs.transcript_router(system).route_layer(login)))
// Now, under the tokens of the node
App::new().routes(move |system| runs.routes(system))
// Or still under your own login
App::new().http(move |router, system| router.merge(Router::from(runs.routes(system.clone())).route_layer(login)))
```

Under your own login, whoever passes it can now also [read the files of a run and stop
it](../guide/agents.md#a-run-over-http). The path of the transcript is the same. Two errors differ: a
run that is not there has the problem type `no-such-instance`, and a key that is not valid is a `400`. The data of `end`
is no longer always `{}`: it is `{"cut": true}` when events are missing.

### Agent runs in 0.43.0

Do these four steps if you host agent runs (`cicada-agents`).

**1. Build both images again**, the agent's and the door's, from the sources of 0.43.0, and name them in your catalog
([build an agent image](../guide/agents.md#build-an-agent-image)). With older images:

- on the old door image, every run with a door ends with `countsIncomplete: true`;
- on the old agent image, a subagent that asks for a model by a name, such as `haiku`, is refused at the door, and a run
  that uses `models` or `keepThoughts = false` ends `failed` with `badInput`.

**2. Name the other models of a run in its spec.** A run could use every model of the catalog. Now it uses its `model`
and those in the new list `models`:

```json
{"kind": "claudeCode", "model": "claude-opus-5-5", "models": ["claude-haiku-5-5"]}
```

Without `models`, a subagent that asks for `haiku` works with the run's own model, which can cost more. An agent file
that names another model by its full ID is refused, and so is a server tool that asks for one.

If your catalog has `claude-opus-4-6`, add `context-1m-2025-08-07` to its `betas`: Claude Code sends that beta for a
subagent on this model ([the models of a run](../guide/agents.md#the-models-of-a-run)).

**3. Change your own code**, if you build specs or policies in Rust:

```rust,ignore
// A spec: the variant has a new field.
HarnessSpec::ClaudeCode { model, models: vec!["claude-haiku-5-5".into()], /* the rest as before */ }
// Your own RunPolicy: add the models of the spec.
let llm = ResolvedLlm::new(&door_config, &llm_config, model, budget)?.models(&llm_config, models)?;
```

**4. Record your contract snapshots again.** `AGENTS_VERSION` goes from 7 to 8, so the three types of your runs register
a new version. Run your snapshot tests with `CICADA_UPDATE_CONTRACTS=true` once and commit what they write. You need not
raise your own `Runs::VERSION`. Runs that wait or go on need nothing: they finish on the new nodes with the models that
they started with.

## Upgrade to 0.42.0

Do these steps in this order. Nodes of 0.41.0 can keep running while you upgrade, but **you cannot go back**: once the
first new node has started, a node of 0.41.0 no longer opens the database.

1. If your node is a Rust program of your own, build it with 0.42.0 first: [change your code](#change-your-code-for-0420).
2. [Check the database and the settings](#before-the-first-node-of-0420).
3. [Start the new nodes, then the workers, then the clients](#start-the-nodes-workers-and-clients-of-0420).
4. [Use what is new, and repair what waits](#after-the-last-node-of-0420), once no older node runs.

Actors, waiting messages, flow runs, failures and running containers all go on.

### Before the first node of 0.42.0

**Check the version of your PostgreSQL server: 0.42.0 needs 12 or later.** Ask it in `psql`:

```sql
SHOW server_version;
```

If it is 11 or older, move the database to 12 or later before you start the first new node. A new node refuses an older
server at its start, names both versions and changes nothing in the database, so the nodes of 0.41.0 go on. SQLite is
not concerned.

**Make a backup.** It is the only way back.

**Choose the moment: the first new node builds four indexes while writes wait.** The database moves to schema version
28. The indexes are on the outcomes (the open failures, and the correlation id), on the pending messages (the correlation
id) and on the actors (the paused ones). A node builds them at its start, before it takes work.

On PostgreSQL, sends, claims and commits wait while an index is built on their table; reads go on. Each index takes one
read of its table: with a million outcomes less than a second in our measurement, and longer on a slow disk. A send, a
claim or a commit on a running node that waits longer than the socket timeout (30 s by default) fails as unavailable.
The nodes go on by themselves once the index is there. On SQLite every write waits until all four are built. So:

- With some thousand rows you notice nothing.
- To see how much there is, run `SELECT count(*) FROM outcomes`, and the same for `messages` and `actors`. With
  `PostgresOptions::schema` set, put the schema in front, as in `FROM orders.outcomes`.
- With millions of rows, start the first new node at a quiet moment.
- With so many that an index can take 30 s, do not roll: stop every old node, start one new node, wait until it is
  ready, then start the rest.
- Give a start probe enough time, so that nothing stops the node while it builds. A migration that was stopped is rolled
  back, and the next start goes on from there.

**If you set the size of the PostgreSQL pool yourself, check that it is large enough.** A node needs its concurrency,
plus 4, plus one connection for each projection. The stock server now always keeps two projections, the flow runs and
the container jobs, so with the default concurrency of 16 it needs 22. The default pool of `App` and of the stock server
counts them. A `CICADA_STORE_POOL_SIZE` or a `--store-pool-size` that is too small logs a warning at the start, with the
number that the node needs. So does `PostgresOptions::max_pool_size` in a node without `App`, where it stays 20 unless
you set it.
Look too whether `max_connections` of the database has room for the pools of all nodes.

**Replace a token of the stock server that has a comma or a colon in it.** `CICADA_OPERATOR_TOKEN` and
`CICADA_WORKER_TOKEN` now take several tokens with commas, each with an optional name before a colon. An old token with
one of these characters is cut in two there, and its clients get a `401`. The server tells you at the start when it can
see it: a part is under 32 characters, or the text before the colon cannot be a name. **It cannot see every one**, and
what it takes for a name shows in the log. So look at your tokens yourself. Those of `openssl rand`, hex or base64, have
neither character:

```sh
export CICADA_WORKER_TOKEN=$(openssl rand -hex 32)
```

**Remove `CICADA_FLOWS`** from the settings of the stock server. It is no longer read: the server lists the runs of every
flow.

**Look at the room on the volume of the stock server's image.** The image now keeps the logs and files of containers
([ADR 0142](../adr/0142-an-output-store-in-the-stock-server.md)). They go to `/data/outputs`, in the volume that had only
the SQLite store before:

- **How much:** the whole log of every container, at most 64 MiB each, and the files that a request asks for, at most 64
  MiB each, for 30 days. So a hundred jobs a day with 1 MiB of log take about 3 GB. When the volume is full, the SQLite
  store on it cannot write either.
- **To keep less**, set `CICADA_OUTPUTS_KEEP_DAYS=7`. **To turn it off**, set `CICADA_OUTPUTS=none`. That ends the
  removal too, so delete `/data/outputs` by hand if you kept something there before. To keep it elsewhere, give
  `CICADA_OUTPUTS` [an S3 bucket](../guide/server.md#keep-logs-and-files).
- **When the server cannot write there**, it logs a warning, keeps nothing and runs as before. That is so with a
  read-only `/data`, on a full volume, and after a start as root [with the Docker
  socket](../guide/server.md#run-containers).
- **Give each server a place of its own.** Only the nodes on one PostgreSQL store share an S3 address.
- **Whoever has a `read` token** can read the whole logs, no longer the last lines alone.

The binary outside the image keeps nothing, as before.

### Start the nodes, workers and clients of 0.42.0

**1. The nodes.** Start new ones, then stop the old ones. Do not restart a node of 0.41.0: it is refused.

**Upgrade all nodes and workers that host one of these types together.** Their contract has a higher version, and the
first new node or worker that hosts one replaces its registration. An older node then runs no more turns of that type
and goes on with its others. **An older worker over HTTP stops as a whole** at its next request for work, with its types
that did not change too:

| Type | What changed |
| --- | --- |
| Every container job, those of agent runs too | Base version 2: the state holds the container's name, its start and its end ([ADR 0132](../adr/0132-container-jobs-over-http.md)). It is Cicada's part, so leave the `VERSION` of your `ContainerJob` alone |
| `cicada.container` | Also version 2 of its own: a request can name `outputs` |
| `cicada.permits`, `cicada.placement` | Version 3: since when a request waits or holds ([ADR 0129](../adr/0129-since-when-a-request-waits.md)) |
| `cicada.dead-letters` | Version 2: the message `DiscardAll` |

What is stored stays. A request to a pool from before the upgrade has no `since`, and a container job from before it
has no start. If only some nodes host a type, upgrade those first. **Do not leave a worker behind that alone reaches the
Docker of its containers.**

**2. The workers over HTTP**, once the nodes they talk to are on 0.42.0, and those that host a type of the table first.
A worker of 0.42.0, in Rust or in TypeScript, says [what it is](../guide/http.md#say-what-the-worker-is) in each request
for work. A node of 0.41.0 does not know that field and refuses the request with `400`, and the worker stops. A worker
of 0.41.0 keeps running with nodes of 0.42.0 only when it hosts none of the types in the table. A worker that hosts the
dead letters has a second reason to come after the nodes: an older node refuses its redrive. `CICADA_NODE_LABEL` reaches
a worker over HTTP too, and a blank one is a usage error there now, as it is for a node.

**3. The clients, the `cicada` command line and your scripts.** Older ones go on with new nodes. New ones do not with old
nodes:

- `stats` and `get projections` fail, and the header of the terminal UI shows the nodes and says `no counts`. In
  TypeScript `cicada.stats` and `cicada.projections.undeclared` throw a `ResponseError`.
- An older node ignores the new filters of `GET /outcomes` and `GET /messages`, and `paused=true` of `GET /actors`: it
  lists the others too. `ActorClient` and the TypeScript client fail when an answer shows that it did; a script of your
  own does not notice.
- `cicada replace state` gets a `404`. A `cicada logs -f` or a `followLog` that connects again to an older node ends with
  its `404`.

**While both versions run**, [the node table](../operations.md#node-table) shows no settings for the older nodes. The
outcomes they write have no `node` and no `startedAt`. A turn that such a node claimed has no `startedAt`, or that of an
earlier turn of that actor. The first new node builds the list of flow runs again, beside the one it has. Until that is
done `GET /flows` says `complete: false`, and `GET /projections/cicada.flow-runs` gives the old rows, without the new
fields. In Rust their `phase` is `None`.

### After the last node of 0.42.0

Wait with each of these until no older node runs:

- **Names on tokens, several tokens in a variable, and `read`.** An older node takes the whole text of a variable as one
  token, so with `vm1:<new>,vm1:<old>` it answers every client with a `401`, and it does not know `CICADA_READ_TOKEN`. In
  a host of your own an older node does not start on a line of `App::tokens` with a name, two scopes or `read`. The lines
  you have stay valid. Who only looks at a node [needs no operator token](../guide/app.md#authentication) any more
  ([ADR 0126](../adr/0126-a-read-scope-and-names-on-tokens.md)).
- **[Pause a type](../operations.md#pause-a-type).** An older node does not know the pause and goes on with the type, for
  its workers over HTTP too. Until then pause actor by actor.
- **[Dismiss failures](../operations.md#dismiss-a-failure).** A bulk retry through an older node sends a dismissed
  message again, and an older node refuses the new filters with `400`.
- **Retry messages of `cicada.supervisor`**, in a bulk retry too. Wait here for every worker that hosts it as well. A
  retried old `Escalate` can restart a healthy supervisor when a host of 0.41.0 handles it.
- **Flows that use `outputs`** of `cicada.container`. An older host of it drops the field and keeps no file.

Then look for flows that still wait for a `Reply` that failed and was retried before the upgrade: retry the failed
`Reply` once more by its id. A retry [keeps the sender of a message](../adr/0134-a-retry-keeps-the-sender.md) now, so the
flow takes it.

### Change your code for 0.42.0

Build, and change what the compiler names. **It does not name these five:**

- **A command of your own named `dismiss`, `download`, `logs` or `replace`**, or with such an alias, fails every start,
  as Cicada has commands with these names now: [dismiss a failure](../operations.md#dismiss-a-failure), [the
  files](../guide/containers.md#download-the-files-of-a-job) and [the log](../guide/containers.md#read-the-log-of-a-job)
  of a container job, and [the repair of a state](../operations.md#repair-the-state-of-an-actor). Rename yours.
- **What your host stores under a container's name before the container starts is removed.** With an output store the
  actor now [empties that place](../guide/containers.md#a-new-container-starts-with-an-empty-store) before it makes a
  container. If your host puts something there, add `const CLEAR_STORE: bool = false;` to its `impl ContainerJob`.
- **Flow routes in a router of your own** need an `operator` token, where a `worker` token was enough: see
  [below](#routes-and-tokens-in-0420).
- **A host that has `flow_routes` and no list of runs** answers `GET /flows` with a `404`, and logs a warning. Add
  `.project(FlowRuns)`.
- **An actor that compares `turn.message().from`** takes a retried message as one from its first sender.

#### The list of flow runs in 0.42.0

`FlowRuns` finds the flows itself, also those that workers in other languages host. Write one line in place of the names:

```diff
-    .project(FlowRuns::of::<Onboarding>().flow::<Offboarding>().flow_named("flows.billing"))
+    .project(FlowRuns)
```

`of`, `flow`, `named` and `flow_named` are gone. The list then has the runs of every registered flow, also of those that
you did not name. If your code reads the list for some flows only, add `.filter("type", …)`.

#### Routes and tokens in 0.42.0

`App::routes` takes routes with their description, and `flow_routes` returns such an `ApiRoutes`. `App::routes(flow_routes)`
needs no edit. If you merge or nest the flow routes into a router of your own there, give them a call of their own, as a
plain `Router` drops their description, and with it their scope:

```rust
use axum::{Router, routing::get};
use cicada::actors::{FlowRuns, flow_routes};
use cicada::app::App;

let app = App::new()
    .project(FlowRuns)
    .routes(|_system| Router::new().route("/reports/latest", get(|| async { "all good" })))
    .routes(flow_routes);
# let _ = app;
```

- For a prefix write `.routes(|system| flow_routes(system).nest("/v1"))`. The command line and the clients do not find
  the routes there.
- Without `App`, `router.merge(flow_routes(system))` works as before. For a layer on the flow routes write
  `Router::from(flow_routes(system)).layer(…)`.
- `flow_openapi_document()` is gone: use `flow_routes(system).document()`. `docs/openapi-flows.json` is gone too, as
  `docs/openapi.json` has these routes.
- Two routes of `App::routes` whose documents give one schema name to different schemas fail the start, with the name in
  the error. A closure without a type, such as `|_| todo!()`, needs one.
- `WORKER_ROUTES`, `OPEN_ROUTES`, `FLOW_ROUTES` and `route_scope` are gone. If you check tokens yourself, take `scopes()`
  of an `ApiRoutes`, such as the one of [`actor_api_documenting`](../guide/http.md#add-your-own-routes-to-the-document),
  and ask it `needed(method, matched_path)`: it gives the scopes that are enough, or `None` for an open route. `Scope` has
  the variant `Read` now, for which a `match` needs an arm.
- If you generate a client from the OpenAPI document: its title is `Cicada HTTP API`, and 15 schemas that nothing
  referred to are gone, such as `PageQuery` and `ActorPath`. `GET /openapi.json` takes a `read` or a `worker` token.

#### Containers in 0.42.0

- **To [list the jobs](../guide/containers.md#see-container-jobs-over-http)**, with their logs and files, add
  `.project(ContainerJobs)` and `ContainerRoutes`, in this release or later. Whoever has a `read` token can read these
  files.
- **An `OutputStore` of your own that drops lines** in `append_logs` must implement
  [`keeps`](../guide/containers.md#keep-outputs), or a reader can miss lines. If you wrap a store, pass `keeps` and
  `open_file` on: without `open_file` a download holds the whole file in memory.
- **Code that reads a container on from the store** passes `end.read_from()` to `logs_since` and `follow_logs`, in place
  of `end.cursor`: a stored log [starts with a cursor](../guide/containers.md#one-write-for-lines-and-cursor) before it
  has lines.
- **A `ContainerRuntime` of your own** sets `id` of each `ContainerSummary` in its `list`, or the [log
  archiver](../guide/containers.md#archive-the-logs) can miss a container that was made again under its name. If you wrap
  a runtime, [forward `logs_tail`](../guide/containers.md#write-or-wrap-a-runtime).
- **A test that compares `FakeRuntime::list`** with `ContainerSummary::new(…)` compares the `name` and the `status`, as
  the `id` differs.

#### Messages, failures and counts in 0.42.0

**A bulk retry in Rust takes the filters of the list** ([ADR 0135](../adr/0135-dismiss-failures-and-retry-by-the-list.md)).
Over HTTP and on the command line a retry by ids, prefix or type works as before.

- `ActorClient::bulk_retry` takes a `BulkFailuresRequest`: write `BulkFailuresRequest::ids(…)` for `BulkRequest::ids(…)`
  and `BulkFailuresRequest::prefix("order/")` for `BulkRequest::filter("order/", None)`; its `message_type` is a field.
- `ActorSystem::bulk_retry` takes a `FailureSelection`: write `FailureSelection::Ids(…)` for `BulkSelection::Ids(…)`, and
  `FailureSelection::Matching(OutcomesQuery::new().prefix("order/").message_type("Pay"))` for `BulkSelection::Filter`.
- `bulk_cancel` keeps its types.
- A bulk retry with a filter [stops after 5 seconds](#scripts-and-clients-over-http-in-0420).

`ActorSystem::list_pending` takes a filter or a prefix, but no `&&str` and no `&Arc<str>`: write `prefix` for `&prefix`,
or `&*prefix`.

`GET /stats` always has every count, and has them per type ([ADR
0137](../adr/0137-counts-per-type-and-the-paused-actors.md)):

- `StatsView::failed` in Rust is a `u64`. Write `stats.failed` in place of `stats.failed.unwrap_or(0)`.
- `StoreStats` is no longer `Copy`: borrow it, or write `.clone()`. If you build one in a test, start from
  `StoreStats::default()`.

Two enums have a new variant, for a `match` without a wildcard: `OpError::DeleteStopped`, a [bulk
delete](../operations.md#pause-resume-or-delete-many-actors) that failed half way, and `DeadLettersMsg::DiscardAll`.

If you wrap a `TurnSource`, forward `lease_turns_about` as you do `lease_turns`; in TypeScript, pass the fifth parameter
of `lease` on. Without that the turns still run, and the list of workers shows less.

#### Structs with new fields in 0.42.0

Add the new fields where you build one of these yourself, most often in a test:

| Struct | Add |
| --- | --- |
| `OutcomeRecord`, `OutcomeView` | `retried_by: None`, `dismissed_at: None`, `node: None`, `started_at: None` |
| `MessageStatusView` | `retried_by: None`, `dismissed_at: None`, `started_at: None` |
| `RunningTurn`, `RunningTurnView` | `started_at: None`. A pattern on `MessageStatus::Running` without `..` names it too |
| `TurnSend`, `TurnSendView` | `retry_of: None` |
| `TypeView` | `paused: false`. For `TypeView::from(&registered)` write `TypeView::of(&registered, paused)`, with `paused` from `ActorSystem::paused_types` |
| `WorkerInfo`, `WorkerView`, `LeaseTurnsRequest` | `about: None` |
| `WorkerConfig` | `..WorkerConfig::default()` at the end, for `label` and `app_version` |
| `NodeInfo`, `NodeView` | `settings: None` |
| `ProjectionListView` | `undeclared: vec![]` |
| `StartFlowRunRequest` | `labels: Default::default()` |
| `ContainerState` | `name: None`, `started_at: None`, `ended_at: None`; `ContainerState::new` has them |
| `PermitHolder`, `WaitingRequest`, `PlacementHolder`, `PlacementAsk` | `since: None` |
| `ApiConfig` | `..ApiConfig::default()` at the end, for `app_version` |

```rust
use cicada::axum::ApiConfig;

let config = ApiConfig { max_request_body_bytes: 1 << 16, ..ApiConfig::default() };
# assert_eq!(config.app_version, None);
```

#### Tests of contracts in 0.42.0

If you keep [snapshots of contracts](../guide/core.md#contract-snapshots), those of the types in [the table
above](#start-the-nodes-workers-and-clients-of-0420) differ, with your own container jobs among them. Run your tests once
with `CICADA_UPDATE_CONTRACTS=true`, and look at the diff: no other type has a new version. The description of a message of
`cicada.supervisor` changed too, which only a test of the full text sees.

A test that expects a node to refuse the dead letters or a pool that an older Cicada registered fails now: the higher
version replaces the registration. Take that check out.

#### Scripts and clients over HTTP in 0.42.0

- **Read a listing until `next` is null** when you use the new filters of `GET /outcomes` and `GET /messages`: with
  `messageType`, `errorContains` or `node`, or with `overdue` and `correlationId`, a page can be empty while there are
  more ([list outcomes](../guide/http.md#list-outcomes)). Listings without the new filters answer as before.
- **Repeat a bulk retry with a filter while `more` is true.** It now stops after 5 seconds, also with fewer than 1000
  messages sent. This holds for `POST /messages/bulk-retry`, and for `cicada retry messages`, which says that more
  remain.
- **A script that reads the tables of the command line** finds new columns: `PAUSED` in `get types`, `STUCK` in
  `get run` and `get runs`, and `STARTED` in `get turns`. `get run` prints the steps below its table. `stats` has a row
  per type, and the total in the last one, under `*`. Read `-o json` in a script: there the total of `stats` is at the top
  level as before.
- **In TypeScript** the types of query parameters, such as `wire.PageQuery`, no longer allow `null`.

## Upgrade to 0.41.0

### One line for every crate

The core is now the crate `cicada-core`, and `cicada` holds it with every other crate behind a feature ([ADR
0123](../adr/0123-one-dependency-line.md)). Your lines keep working and your code compiles as it is. **Two things
change that no compiler tells you:**

- **Log targets.** The modules of the core log as `cicada_core::…`. A filter on one of them, such as
  `RUST_LOG=info,cicada::runtime=debug`, matches nothing any more: write `cicada_core::runtime=debug`. `cicada=debug`
  still matches all of Cicada, and the turn log keeps its target `cicada::turns`. Only the core's targets changed: the
  other crates keep theirs, such as `cicada_app` and `cicada_actors::flow`, also when you use the one line.
  `cicada::actors` is a path in code and never a target, so a filter on it matches nothing.
- **`[patch]`.** A patch of `cicada` alone, such as to your fork, no longer replaces the core: the other crates use
  `cicada-core` directly. Patch `cicada-core` too, and every other Cicada crate you use.

You can move to the one line at any time:

1. Put the features of your crates on the line of `cicada`, and remove the lines of the other crates:

   | Line you remove | Feature of `cicada` |
   | --- | --- |
   | `cicada-app` | `app`, and `tui` for its `tui`; the store features stay on `cicada` |
   | `cicada-actors` | `actors`; its `http` comes with `app` or `axum` |
   | `cicada-containers` | `containers`; `docker`, `objects`, `objects-aws` and `objects-azure` keep their names |
   | `cicada-agents`, `cicada-client`, `cicada-axum`, `cicada-otel` | `agents`, `client`, `axum`, `otel` |
   | `cicada-test`, and the feature `testing` of `cicada-containers` | `test`, on a line in dev-dependencies |

2. In your code, write `cicada::app::` for `cicada_app::`, and the same for each other crate. This command does it in
   every Rust file under the current folder. It leaves strings alone, as a log filter such as
   `"info,cicada_actors::flow=debug"` must stay as it is:

   ```sh
   grep -rlE --null --include='*.rs' --exclude-dir=target 'cicada_(app|actors|containers|agents|client|axum|otel|test)::' . |
     xargs -0 perl -0777 -pi -e '
       s/(r(#*)".*?"\2|"(?:\\.|[^"\\])*"|\x27\\?"\x27)|\bcicada_(app|actors|containers|agents|client|axum|otel|test)(?=::)/$1 \/\/ "cicada::$3"/gse'
   ```

3. Build, and change by hand what the compiler still names. The command leaves a crate's name without `::` after it:
   write `use cicada::app;` for `use cicada_app;`, `use cicada::client as api;` for `use cicada_client as api;`, and
   remove `extern crate cicada_app;`. It also leaves a path in a string, such as `#[serde(with = "cicada_client::…")]`.
4. Check your log filters, which no compiler checks. This lists the strings in your code that name `cicada::`:

   ```sh
   grep -rnE --include='*.rs' --exclude-dir=target '"[^"]*cicada::' .
   ```

   In a filter, only `cicada::turns` is right. Write `cicada_core::…` for a module of the core, and `cicada_actors::…`
   for `cicada::actors::…`: the command can take a filter for code after a comment with a single `"`. Look at `RUST_LOG`
   in your deployment files too.
5. Remove `serde` and `schemars` if you use only the [macros](../guide/core.md#define-an-actor-type).

[Choose the features](install.md#choose-the-features) has the whole table.

### The other changes of 0.41.0

**Migrations 15 to 18 are additive**: start new nodes first, then stop old ones, and do not restart 0.40.2 nodes
against the migrated schema. Migration 15 adds the column `outcomes.retried_by` and marks the failed and cancelled
messages whose copy the store still holds. Migration 16 adds an index on `outcomes` for the listing of one actor's
outcomes, and migration 17 replaces the index that a sweep uses. Migration 18 gives each life of an actor a number, so
that a projection never stores the rows of a deleted actor for one created again at the same address. A 0.40.2 node can
still store such rows until it stops. No projection is built again.

On PostgreSQL migrations 15 to 17 lock the table `outcomes` until they are done. Sends, turn commits and reads of a
message's status on the running nodes wait for them, and one that waits longer than the socket timeout (30 s by default)
fails as unavailable. The time grows with the number of rows in `outcomes`, so:

- Start the first new node at a quiet moment.
- With a large table, do not roll: stop every old node, start one new node, wait until it is ready, then start the
  rest. To see how large the table is, run `SELECT count(*) FROM outcomes`; with `PostgresOptions::schema` set, put the
  schema in front, as in `FROM orders.outcomes`.

Migration 18 follows in a transaction of its own and locks `actors` for a moment, whatever its size.

Run operator retries only through new nodes: a retry through a 0.40.2 node sets no mark, so a later
[bulk retry with a filter](../operations.md#retry-after-an-incident) sends that message again.

**A 0.40.2 node still checks with its own code** after a newer contract replaced a type it hosts: it answers `422` to a
message or an address that only the new contract takes, and to a new field when its decoder is strict. Send those only
when no 0.40.2 node serves requests any more. From 0.41.0 on, [an old node takes them](#roll-out-a-changed-type).

**Durations have [new forms](../guide/http.md#http-api)**, such as `"1s"` and `1000`: send them only when every node runs
0.41.0, as a 0.40.2 node refuses them, also inside a payload that a new node accepted.

**Use `create_on_send` only once every node runs 0.41.0.** With it a type lets
[its first message create the actor](../guide/core.md#create-an-actor). A node of 0.40 still refuses its own sends to an
actor that does not exist, and a server of 0.40 refuses a worker that registers such a type. So take two steps:

1. Upgrade every node, with your types as they are.
2. Add `create_on_send` (`createOnSend` in TypeScript) to a type, raise its `VERSION`, and start that code.

**Give a type a retry policy only once every server runs 0.41.0.** With
[`fn retry()`](../guide/core.md#retry), or `retry` in TypeScript, a worker over HTTP sends the policy with a failed turn.
A server of 0.40 refuses that report: the message waits until the lease runs out, runs again, and fails at the
[claim limit](../guide/core.md#claim-limit). A type without a policy is not affected, and nor is one that only your
nodes host.

**The scheduler has a new contract, version 2** (`cicada.scheduler`): an `Update` can take the retry policy away with
`clear_retry`. The first new node replaces the registration, and nodes of 0.40 then claim no turns of schedulers; saved
schedulers stay as they are. Add `clear_retry: false` where your code builds a `SchedulerMsg::Update`. `ensure` with a
state without `retry` sends `clear_retry: true`, so upgrade the nodes before a client that calls it: a node of 0.40
ignores the field and keeps the old policy. `ensure` of 0.40 stored a policy of one run at its second call, which the
next `ensure` of 0.41 takes away.

**`TurnFailure` has the field `default_retry`.** Only code that builds one by hand changes, such as a `TurnSource` of your
own or a test: add `default_retry: None`. It is no longer `Eq`; compare with `==` as before.

**The door's settings move to a catalog section of their own, `door`.** This breaks every agent catalog with an `llm`
section. Move three keys, in the change that brings the new nodes; a node of 0.41.0 that finds one of them under `llm`
does not load the catalog, and its error says where they went:

| Before | Now |
| --- | --- |
| `llm.image` | `door.image` |
| `llm.egressNetwork` | `door.egressNetwork` |
| `llm.doorLimits` | `door.limits` |

```toml
[door]
image = { reference = "registry.example.com/agents/door@sha256:9b1d0c3a" }
egressNetwork = "agents-egress"
limits = { cpuMillis = 500, memoryBytes = 536870912 }   # optional

[llm]   # upstream, keySecret, models, budget and the rest stay
```

- A host that runs only `command` specs deletes its `llm` section and keeps [`door`](../guide/agents.md#the-door-section).
  A `claudeCode` spec is then refused with `llm.missing`.
- In Rust, build a `DoorConfig::new(image, egress_network)` and set `CatalogConfig::door`. `LlmConfig::new` no longer
  takes the image and the egress network.
- A host's own `RunPolicy` passes the door's settings first: `ResolvedLlm::new(&door, &llm, model, budget)`. For a
  `command` spec without an LLM it uses `ResolvedLlm::door_only(&door)`.

What a run saves does not change, so runs under way go on.

**Rebuild the door's image from v0.41.0** and point the catalog's `door.image` at it with the new nodes. The node gives
the door its memory, 512 MiB by default now. The image holds the rest: the door takes a place before it reads a body,
and counts a request from its start ([the budget](../guide/agents.md#the-budget)). `door.json` and `usage.json` keep
their format, so an older image still runs, without these two.

**The agent types' contracts change once, in a rolling upgrade.** `AGENTS_VERSION` goes from 6 to 7, as the default
memory of a run's door goes from 256 to 512 MiB and the contracts name that default. The run, container and door types'
versions rise, and the nodes of 0.41.0 take them over once one has registered; the older nodes stop claiming them.
Record the contract snapshots of your agent types again with `CICADA_UPDATE_CONTRACTS=true`, once for all three. A
catalog that sets the door's `memoryBytes` keeps its value: raise it to 536870912 or more, or leave it out.

**Going back needs a backup.** Once a node of 0.41.0 has registered the types, a node of 0.40 that still runs finishes
the turn it is in and claims no more turns of them, so a run under way waits for a node of 0.41.0. A node of 0.40 that
starts again is refused, for the lower versions and for the migrated schema. When you restore a backup to run 0.40,
restore the catalog of that release too, with its door image under `llm`.

**A flow gets the error of its own step** ([when a step fails](../guide/actors.md#when-a-step-fails),
[ADR 0113](../adr/0113-flows-caught-errors-signals-parallel-steps-step-retry-and-run-retry.md)). A step that failed for
good ended the run before, also when the code ignored the error; now such code goes on. Before you upgrade, find it:

```sh
grep -rnE --include='*.rs' 'let _ = (step|cleanup)\.run|\.await\.(ok\(|unwrap_or|is_ok|is_err)' src
```

Look at each `let _ = step.run(…)`, `.ok()`, `unwrap_or` and `match` on a step's result: add `?` where the run must
still fail. A call over several lines hides from `grep`, so read the flows that have cleanup or payment steps. Code with
an exhaustive `match` on `JournalEntry` needs arms for `StepFailed` and `Signal`, one on `FlowMsg` arms for `Signal` and
`Retry`, and a struct literal of `FlowState` the fields `tries`, `signals`, `main_failed`, `failed_step` and `retries`:
end it with `..FlowState::new(input)`.

**A step's closure returns any error, and some closures must name it** ([a flow's steps](../guide/actors.md#flows)).
`step.run`, `step.all` and `step.both` took only a `HandlerError`. Now Rust must learn the error type from the closure.
One that does not say it stops compiling with E0283, "type annotations needed". Edit it like this; the same holds in a
cleanup:

| Your closure | Edit |
| --- | --- |
| `charge(&key).await` for a `HandlerError`, or an `Err(HandlerError::…)` in the body | None |
| `Ok(charge(&key).await?)` | `charge(&key).await` |
| Several `?`, then `Ok(value)` | `Ok::<_, HandlerError>(value)` |
| `async { Ok(()) }` | `async { Ok::<_, HandlerError>(()) }` |
| `.await.map_err(HandlerError::new)` | Still compiles; you can remove it |

A permanent failure with causes now says them: the reason of `HandlerError::permanent_from(e)`, in every actor, is the
message of `e` and those of its causes, joined by `: `. Look at code that compares such a reason with a fixed text.

**Every flow's contract changes once, in a rolling upgrade.** `cicada_actors::flow::FLOW_VERSION` goes from 2 to 3, as
the journal gains the failed step, the signal and the `onCancel` of a request, the state `tries`, `signals`,
`mainFailed`, `failedStep` and `retries`, a kept reply `retry`, and the flow the messages `Signal` and `Retry`. The first new node replaces
each flow type's registration, and nodes of 0.40.2 then claim no more turns of the type; you raise no `VERSION`. Runs
saved since 0.17 replay as they are, also those between two attempts of a step. Record the contract snapshots of your
flows again with `CICADA_UPDATE_CONTRACTS=true`: they show `"baseVersion": 3`, `stepFailed`, `onCancel`, `tries`,
`Signal` and `Retry`. A `match` or a literal of `JournalEntry::Send` that names every field needs `on_cancel`, and one of `FlowReply`
`retry: false`.

**A failed run can be retried**, also one that failed before the upgrade ([retry a failed
run](../guide/actors.md#retry-a-failed-run)). An actor that started the run then gets a second outcome for it, so code
that takes a run's first outcome as its last must accept another. A run that failed because a run it had requested
failed runs that one again too, so retry the caller only. A run from before 0.41.0 whose reason starts with
`cleanup: ` refuses the retry, as nothing tells whether it was cancelled.

**`FlowRun::start` returns a handle, and the actor API is two traits.** Three edits in Rust:

- `FlowRun::start` returns a [`FlowHandle`](../guide/actors.md#start-a-run-and-await-its-result) instead of a `bool`.
  Where you used the `bool`, add `.created()`: `if run.start(api, input).await?.created()`.
- Your own `ActorApi`, such as a fake in a test, becomes two impls: `create_actor_with`, `send_message` and `watch` move
  to `impl ActorCalls`, with the new `read_state` and `delete_actor`; `node_id`, `hosted_types` and `store_node` stay in
  `impl ActorApi`, which needs no `#[async_trait]`.
- Code that calls `create_actor_with`, `send_message` or `watch` on an `HttpActorApi` itself adds
  `use cicada::ActorCalls;`. A hook with its `Arc<dyn ActorApi>` stays as it is.

**The container actor checks its prefix label**, `cicada.container.prefix`, before it adopts, starts, reads, stops or
removes a container, and leaves one without it alone ([rules for hosts](../guide/containers.md#rules-for-hosts)). It has
labelled every container it makes since 0.22.1, so most hosts have nothing to do. Two cases need work:

- A `ContainerRuntime` of your own must keep the labels of a spec, and find containers by them in `list` or implement
  `has_label`. With one that drops them, a job ends `missing` with "the container name … is taken": at the first poll
  when it asked for progress, else when its container ends, at a `Stop` or `Remove`, or at its deadline. The container is
  left as it is. A create step that runs again ends `notStarted`. Fix the runtime before you upgrade the nodes.
- A container made before 0.22.1 carries no label, so its job ends in the same way, and no message removes the
  container. Send its actor `Remove` before you upgrade, or remove it by hand afterwards with `docker rm -f NAME`.

**The container actor removes a container at its end**, once the tail of its log is in the end and, with a store, its
outputs and its log up to [the cap](../guide/containers.md#the-cap-of-a-stored-log) are in the store. The rest of the
log and of the container is gone then ([removal at the end](../guide/containers.md#removal-at-the-end) says after which
ends). Before, every ended container stayed until `Remove`. To keep that, add one line where you build the settings:

<!-- doctest
@@4
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust
use cicada::containers::ContainerSettings;

let mut settings = ContainerSettings::new("ci-")?;
settings.remove_on_end = false;
```

- Add it when your code reads a container after its end, such as with `copy_out` or `logs`, or give the actor a store
  that [keeps its outputs](../guide/containers.md#outputs-at-the-end). A `LogArchiver` needs one of the two as well: it
  may miss the last lines of a container that is removed at once.
- Without a store, the outputs folder of a job goes with the container, and only the tail of its log is kept. The actor
  warns once in the log when such a job starts: give it a store, or add the line above.
- Keep the `Remove` your code sends after the end: it changes nothing for a removed container, and removes one that
  stayed, such as after `runtimeErrors`.
- With an `output_retention`, the clock now starts at the end, as that is when the container is removed.
- A container that ended before the upgrade stays until its actor gets a `Remove`.

**A turn of a container actor may take one hour**, whatever the node's `--max-turn` is, when its job sets no `MAX_TURN`.
So the pull of a large image fits, where the node's limit held before (15 minutes by default). Two cases need work:

- With a `--max-turn` above one hour, such as `3h`, a longer pull or output copy is now cut off after one hour, and
  starts again. After 6 tries a pull ends the job `failed`, and after 3 a copy leaves the outputs out of the end
  ([a step that takes too long](../guide/containers.md#a-step-that-takes-too-long)). Put your limit in the job:
  `const MAX_TURN: Option<Duration> = Some(Duration::from_secs(3 * 3600));`.
- To keep the node's limit for a job, write `const MAX_TURN: Option<Duration> = None;` in it.

**A node with `--no-auth` refuses web pages** ([ADR 0112](../adr/0112-a-node-without-tokens-refuses-web-pages.md)). A
request whose `Host` is a name with a dot, such as `node.example.com` or `mac.local`, gets `403`; IP addresses,
`localhost`, the names of Compose services and names under `.internal` pass. If clients, workers or the door of an
agent's app tools call such a node by another name, pass `--allowed-hosts node.example.com` or set
`CICADA_ALLOWED_HOSTS` when you upgrade the node: a worker over HTTP stops on a `403`. A page on another origin can no
longer call the node.

**`dev` is a built-in command** ([start a node while you develop](../guide/app.md#start-a-node-while-you-develop)). If
your binary has a command of its own named `dev` (`App::command`), rename it: the binary exits with code 2 otherwise.

**`run` and `signal` are built-in commands too** ([flow runs on the command
line](../guide/app.md#flow-runs-on-the-command-line)). Rename a command of your own with one of these names, for example
to `launch`: `.command("run", …)` becomes `.command("launch", …)`. The binary exits with code 2 on every command line
otherwise, `serve` included.

**A dashboard on loopback needs the same check.** A host that merges routes without a login when `ctx.listen` is
loopback puts them behind it, `router.merge(ctx.refuse_web_pages(dashboard()))`: on a node with tokens a web page still
reaches them otherwise. See [web pages](../guide/app.md#web-pages-and-a-node-without-auth).

**The turn log is on in an `App`** ([the turn log](../guide/app.md#the-turn-log)). Remove your own `.observe(TurnLog)`,
or every line comes twice. If you filter or alert on its lines, note two changes: a turn that failed for good reads
`turn failed, not retried: <reason>`, and `turn done` is a `debug` line, so set `RUST_LOG=info,cicada::turns=debug` to
keep it. The lines your handlers log now carry the span `turn{actor msg}`, unless an observer of yours sets another. To
run without the log, call `App::quiet_turns()` or pass `--turn-log off`.

**A node you build without an `App` and without `TurnLog` no longer logs a message that does not decode** at `info`; that
line is `debug` now, and so is the runtime's own warning for a message at the claim limit. Add `.observe(TurnLog)` to
the builder: it logs these and every other failed turn.

**A message variant written by hand that holds a number or a list fails the start of its node**, as in `Add(i64)` or
`Add(Vec<String>)`. Every send of it failed already. Give the value a name, `Add { value: i64 }`, and raise the type's
`VERSION`, as its contract changes.

**A turn of a worker over HTTP that watches needs `Failed` and `Stopped`** among the messages of its actor's type. Without
them the turn fails now, and the actor used to fail at its first notification. Add both to the type and raise its
`VERSION`. Workers in Rust and TypeScript refused such a watch already.

**The permit and the placement pool have a new contract, version 2** (`cicada.permits` and `cicada.placement`,
[ADR 0111](../adr/0111-a-flow-withdraws-its-request-from-a-pool.md)). The first new node replaces the registration, and
nodes of 0.40.2 then claim no turns of the pools; saved pools and runs stay as they are. If only some nodes host the
pools, upgrade those first: until then the `Withdraw` of a cleanup on a new node is refused for good. Such a run stays
`cancelling`, and its request or grant stays in the pool. Once the new nodes host the pools, send the run a `Continue`,
`cicada send build/b1 --type Continue`, and its cleanup goes on; deleting the run frees them too.

Code with an exhaustive `match` on `PermitsMsg` or `PlacementMsg` needs an arm for `Withdraw`. A flow that asks with
`acquire_with` or `ask_with` and cancels by hand should send `Withdraw` instead of `Cancel`, as the rustdoc of both
shows. Keep the step ids, so that its saved runs replay.

A run cancelled before the upgrade may still wait in its cleanup for a pool that will never answer. To end it:

1. Read the run with `cicada get actor build/b1 -o json`. It is `cancelling`, and the last entry of its `cleanup` is the
   open wait `{id}:wait`, where `{id}` is the id the code gave `take_permit` or `take_place`.
2. In its `journal`, find the entry whose `id` is `{id}`. Its `to` is the pool and its `message` is the id of the
   request, such as `0198c2`.
3. Send the pool a `Withdraw`, for a permit:

   ```sh
   cicada send cicada.permits/agent-runs --type Withdraw \
     --payload '{"request": "0198c2", "reply": {"run": "build/b1", "request": "0198c2"}}'
   ```

   or for a place:

   ```sh
   cicada send cicada.placement/runners --type Withdraw \
     --payload '{"holder": "0198c2", "reply": {"run": "build/b1", "request": "0198c2"}}'
   ```

The pool answers, the cleanup goes on and the run ends `cancelled`. Code that used `acquire_with` or `ask_with` puts its
own request ID or holder id in the first field; `reply.request` stays the message id.

**A send, a create or a watch that is refused is an error now**, on `ActorSystem` too. One change your compiler does not
tell: a refusal that passed a `?` or an `.unwrap()` unseen, such as a send to an actor that does not exist, now stops
your code there. Before, the line looked finished and nothing was sent. When it happens, create the actor first or
[let its type do that](../guide/core.md#create-an-actor); do not catch the error.

Lines that only use `?` stay as they are. Where you read the result, edit it:

| | Before | Now |
| --- | --- | --- |
| Send | `match system.send(&r, msg).await? { SendResult::Accepted(m) => m.id, other => … }` | `system.send(&r, msg).await?.id` |
| | `SendResult::Duplicate(_)` | `receipt.duplicate` |
| | `SendResult::NoSuchInstance` | `Err(ActorApiError::NoSuchInstance(_))` |
| | `SendResult::UnknownType { .. }`, `InvalidPayload { .. }`, `IdConflict(_)` | `Err(ActorApiError::Invalid(_))` |
| Create | `CreateActorResult::Created`, `Exists(_)` | `true`, `false` |
| | `CreateActorResult::InvalidState(_)`, `InvalidAddress(_)` | `Err(ActorApiError::Invalid(_))` |
| Watch | `WatchResult::Created`, `Exists` | `true`, `false` |
| | `WatchResult::NoSuchInstance`, `NotAWatcher(_)` | `Err(ActorApiError::NoSuchInstance(_))`, `Err(ActorApiError::Invalid(_))` |
| All three | `NoSuchType` | `Err(ActorApiError::NoSuchType(_))` |
| | `Err(OpError::Store(StoreError::Unavailable(_)))` | `Err(ActorApiError::Unavailable(_))` |

- This holds for `send`, `send_with`, `send_to`, `create`, `create_with` and `watch`. A receipt has `id`, `deliver_at`
  and `duplicate`; `system.status(&receipt.id)` has the rest of the message.
- A function of yours that returns `OpError` and uses `?` on them returns `ActorApiError`: the other calls of
  `ActorSystem` convert into it.
- The raw calls `send_message` and `create_actor` still give each refusal as a value, and `set_watch` is the raw `watch`.
  The compiler warns when you ignore their answer, also that of `retry_message` and `register_contract`.
- `TestActors::create` returns `true` or `false` too: `assert!(test.create(&r, &state).await)`.

**`outcomes` takes one value in Rust.** `ActorSystem::outcomes` and `ActorClient::outcomes` take an
[`OutcomesQuery`](../guide/http.md#list-outcomes). What you leave out keeps its default: every actor and status, the
oldest first, 100 a page.

| Before | Now |
| --- | --- |
| `outcomes(None, "order/", None, None, None)` | `outcomes(&OutcomesQuery::new().prefix("order/"))` |
| `Some(OutcomeStatus::Failed)`, `Some(instant)` | `.status(OutcomeStatus::Failed)`, `.since(instant)` |
| `Some(&cursor)`, `Some(50)` | `.after(cursor)`, `.limit(50)` |

If you passed an actor's address as the prefix, pass it to `.address(&address)`: a prefix also matches longer addresses.

**`ActorClient::wait_state` takes the longest time to wait**
([wait over HTTP](../guide/http.md#wait-over-http)). The second argument was the time between two reads and is now the
timeout, so code with a short interval still compiles and then gives up early: check every call.

| Before | Now |
| --- | --- |
| `timeout(limit, client.wait_state(&r, every, until)).await??` | `client.wait_state(&r, limit, until).await?` |
| `Ok(Some(value))` | `Ok(value)` |
| `Ok(None)`, the actor does not exist | `Err(ActorApiError::NoSuchInstance(_))` |
| `Err(Elapsed)` of your own `timeout` | `Err(ActorApiError::TimedOut(why))` |
| `Err(ClientError)` | `Err(ActorApiError)` |

**A `TurnSource` of your own returns `SourceTypes`.** Few hosts have one: it is the trait a
[worker](../guide/core.md#run-actors-in-a-worker) leases from. In its `list_types`, write
`Ok(SourceTypes { types, replaces_contracts: false })` for `Ok(types)`. A source that wraps another one returns what
that one gives.

**A stored container log has a cap.** With an output store, the container actor and the `LogArchiver` store at most
100,000 lines or 64 MiB of text of one container's log. For longer logs, raise `stored_log_lines` and `stored_log_bytes`
in both `ContainerSettings` and `ArchiveSettings` ([the cap](../guide/containers.md#the-cap-of-a-stored-log)). A cut log
does not keep its container: the container is removed at its end, and the lines past the cap go with it, but for the
tail in the end's `logs`. It stays only when that tail could not be read, or the outputs could not be collected.

**A `Remove` ends a collection under way.** Send `Remove` after you got the end, or the outputs of a container
that just ended by itself may be left behind.

**Container contracts change once, in a rolling upgrade.** `CONTAINER_VERSION` goes from 0 to 1, as the end's `outputs`
has the new field `logCut` and the actor's state counts the log it reads: the nodes of 0.41.0 take the container job
types over, and you raise nothing for them.

**Raise the `VERSION` of your own types whose messages or state hold a `ContainerEnded` or a `ContainerEnd`.** Record
the snapshots of both again with `CICADA_UPDATE_CONTRACTS=true`.

**Rust code.** Add `log_cut: false` to every `OutputsReport` struct literal, and `log_lines_read: 0`,
`log_bytes_read: 0` and `log_cut: false` to one of `ContainerState`. `LogEnd::new` takes the bytes of the stored texts
as its third argument. An `OutputStore` of your own stores the page's `cut` with its cursor and gives it, with `bytes`,
in `log_end`; run `check_output_store` on it. A store that wraps another and builds a new `LogPage` copies `cut` to it.
The folders and objects written before stay readable.

## Upgrade to 0.40.1

Version 0.40.1 breaks no API, and the store schema, the HTTP API, the guarantees and the contracts do not change. The
`command` and `claude-code` targets of `images/agent/Dockerfile` build on Debian trixie, whose git (2.47) reads a
mirror made with `--ref-format=reftable`; on bookworm's git 2.39 such a run fails to check out and ends `failed` with
the reason `badInput`. Rebuild the `command` and `claude-code` images from v0.40.1; the `sandbox` and `door` targets do
not change. If your mirrors use reftable, move an image of your own to a base with git 2.45 or later
([build an agent image](../guide/agents.md#build-an-agent-image)). An image built `FROM` either target gets trixie's
packages; the bases are tags, so a rebuild takes the packages of its day. Nothing else changes.

## Upgrade to 0.40.0

Version 0.40.0 has no migration, and the store schema, the HTTP API and the guarantees do not change. A model's prices
may step up past a prompt size ([the LLM section](../guide/agents.md#the-llm-section)), a Claude Code run's `usage`
counts the tokens of the whole run, and a `command` run's door gets no tools. It breaks the agent types' contracts and
one struct literal of `cicada-sandbox`, below.

**The agent types' contracts change once, in a rolling upgrade.** `AGENTS_VERSION` goes from 5 to 6, as a resolved
run's prices can hold `above`, which a node of 0.39 refuses (its `ModelPrices` refuses a field it does not know). The
run, container and door types' versions rise, and the nodes of 0.40.0 take them over once one has registered; the
older nodes stop claiming them. Record the contract snapshots of your agent types again with
`CICADA_UPDATE_CONTRACTS=true`, once for all three. A rollback below 0.40.0 while runs are under way cannot take the
raised types back, as for any version raise.

**Move the door image before you give a model a step.** Point the catalog's `llm.image` at the door image of 0.40.0
first: an older door refuses a `door.json` with `above` and exits 2, and the run ends `failed` with the reason `door`
after the runner's 5-minute wait for its door. A section without a step writes no `above`, and a run saved before reads
as before, so both run on older door images.

**Check your prices.** A section that followed the old rule, each model's highest tier, still loads and counts high: a
Haiku run at five times its bill, so a budget stopped it at a fifth of what it allowed. A section that copied the old
example, which priced Claude Haiku 5.5 at its prices below the step, counted its answers past 100,000 tokens of prompt
low. Give Claude Haiku 5.5 its own prices and its step, as in the guide's example, and check every model against the
current price list. A cut answer on a model whose context window is above its step counts at the step's prices, $1.32
on Claude Haiku 5.5 ([the budget](../guide/agents.md#the-budget)).

**A Claude Code run's `usage` counts the whole run.** The tokens of its `usage` event, of `end.json` and of `RunEnd`
are now the sum over Claude Code's `modelUsage`, side requests such as WebSearch's included, as its cost already was.
A run with side requests counts more tokens than before; one without counts the same. The runner in the agent image
does the counting, so move the agent images to 0.40.0; a run on an older runner, and a run ended before, keeps the
main loop's counts ([how a run ends](../guide/agents.md#how-a-run-ends)).

**A host policy's tools no longer reach a `command` run.** The run drops the MCP servers and app tools (`Resolved`'s
`tools` and `app`) that a host's own policy gives a `command` spec, unchecked, and keeps the policy's marks: its door
serves no tools, and its `secret` step reads no tool's secret. A bad server or app section in such an answer no longer
refuses the run with `tool.invalid`; a `claudeCode` run still refuses it. A run saved before keeps its saved check
([MCP servers and the app's tools](../guide/agents.md#mcp-servers-and-the-apps-tools)).

**Rust code of agent runs.** In `cicada-sandbox`, the door's `Price` has the field `above`: add `above: None` to a
struct literal. `ModelPrices` gains `above` too, but it is `non_exhaustive`, so no code breaks: `ModelPrices::new`
makes prices without a step, and `.above(PriceStep::new(…))`, in micro-dollars, adds one.

## Upgrade to 0.39.0

Version 0.39.0 has no migration, and the store schema, the HTTP API and the guarantees do not change. A `command` run
may name an egress profile and gets a door without the LLM, a Claude Code spec may name its `effort`, and the LLM
section may hold a Claude subscription's token ([run agents](../guide/agents.md#the-llm-section)). It breaks the agent
types' contracts and Rust code of agent runs in a few places, below.

**The agent types' contracts change once, in a rolling upgrade.** `AGENTS_VERSION` goes from 4 to 5, as a `command`
run's saved request can now ask for a door without the LLM part (`DoorRequest`'s `withoutLlm`), which a node of 0.38
would not replay. The same raise covers the spec's `effort` and the LLM section's `keyKind` in `ResolvedLlm`. The run,
container and door types' versions rise, and the nodes of 0.39.0 take them over once one has registered; the older
nodes stop claiming them. Record the contract snapshots of your agent types again with
`CICADA_UPDATE_CONTRACTS=true`, once for all three. A rollback below 0.39.0 while runs are under way cannot take the
raised types back, as for any version raise.

**Move the images before you use what is new** ([build an agent image](../guide/agents.md#build-an-agent-image)):

- Point the catalog's `llm.image` at the door image of 0.39.0 before a host gives a `command` spec an egress profile:
  an older door refuses a `door.json` without the LLM part and exits 2.
- Do the same before a section sets `keyKind = "oauthToken"`: an older door refuses a `door.json` with `keyKind`.
- In both cases the run ends `failed` with the reason `door`, and only after the runner's 5-minute wait for its door.
- Move the agent images to 0.39.0 before authors use `effort`: an older runner refuses a run file that names it, and
  the run ends `failed` with `badInput`.
- A section without `keyKind` writes none, and a spec without `effort` names none, so both run on older images as
  before.

**The rule `egress.harness` is gone.** A `command` spec with a profile passes the spec's own check. The run gives it a
door, or refuses it with the new rule `egress.door` when the policy answered without an LLM section; code that matched
`egress.harness` matches `egress.door`. A host's own `RunPolicy` answers a `command` spec with a profile with a section,
as the catalog does: `ResolvedLlm::new(&config, &config.default_model, None)`. A host without an API key writes a
section too, and may leave its key secret unfilled, as a `command` run's door reads no key. A host of such runs hosts
`runs.door()`.

**The door checks a request's top-level `output_config`.** It refuses one that is not an object or holds another key
than a string `effort` (`403`, under the rule `field`), which it forwarded before. The pinned Claude Code sends only
`effort` there ([what passes to the LLM](../guide/agents.md#what-passes-to-the-llm)).

**Rust code of agent runs.** Both `HarnessSpec::ClaudeCode` variants, in `cicada-agents` and in `cicada-sandbox`, have
the field `effort`: add `effort: None` to a struct literal, or `..` to a pattern. In `cicada-sandbox`, `DoorFile`'s
`upstream`, `key_file`, `budget` and `prices` are `Option`s, and `DoorFile::key_path` answers an `Option<PathBuf>`;
`DoorFile::new` still builds a file with the LLM part. `LlmConfig`, `ResolvedLlm`, `DoorRequest` and `DoorFile` are
`non_exhaustive`, so their new fields break no code.

## Upgrade to 0.38.1

Version 0.38.1 breaks no API, and the store schema, the HTTP API, the guarantees and the contracts do not change. The
door lets a `system` message's effort through ([what passes to the LLM](../guide/agents.md#what-passes-to-the-llm)).
Point the catalog's `llm.image` at the door image of 0.38.1: with an older door every Claude Code run fails at its
first request (`authentication_failed`), as Claude Code sends that effort on every request, and the catalog has no
other way around it. Nothing else changes.

## Upgrade to 0.38.0

Version 0.38.0 has no migration, and the guarantees do not change. An agent run that does not start no longer leaves
its record in the output store, and a run's end names its door's outputs. It breaks no Rust code.

**The agent types' contracts change once, in a rolling upgrade.** `AGENTS_VERSION` goes from 3 to 4, as the run's
journal can hold the new step `forget` and `RunEnd` gains `doorOutputs`. The run, container and door types' versions
rise, and the nodes of 0.38.0 take them over once one has registered; the older nodes stop claiming them. A run in
flight goes on under the new code. Record the contract snapshots of your agent types again with
`CICADA_UPDATE_CONTRACTS=true`, once for both changes. A rollback below 0.38.0 while runs are under way cannot take the
raised types back, as for any version raise, and a node of 0.37 cannot replay a journal that holds `forget`.

**A `notStarted` end may have `outputs`**: for a container that was not made, for a store that could not answer the
check, and for `door` or `pool` when the record could not be removed
([how a run ends](../guide/agents.md#how-a-run-ends)). Code that took `outputs` as a sign of a started container reads
the outcome instead. A host that deletes by `outputs` deletes these keys too.

**A not-started run's outputs** named as a stored input are refused with `input.outputs` (no record), no longer
`input.missing`.

**Runs that ended before 0.38.0 name no door outputs.** From 0.38.0 `RunEnd.doorOutputs` is the key of the door's
`/out`. A host that deletes by its ends finds the door of an older Claude Code run at `<prefix>door-<id>`, beside the
agent's `<prefix><id>` in `outputs`, or leaves them to `output_retention`.

## Upgrade to 0.37.0

Version 0.37.0 has no migration, and the guarantees do not change. It gives each agent run a network of its own and
each Claude Code run its [door](../guide/agents.md#the-runs-door), with the LLM section, egress profiles, server tools,
MCP servers and the app's own tools in the catalog, adds [stored inputs](../guide/agents.md#stored-inputs), and makes
a flow run record when it ended. It breaks Rust code in a few places, below.

**Every flow's contract changes once, in a rolling upgrade.** Cicada's base version of flows
(`cicada_actors::flow::FLOW_VERSION`) goes from 1 to 2, as the flow state gains `endedAt`
([ADR 0106](../adr/0106-a-flow-run-records-its-end.md); [how a run ends](../guide/actors.md#how-a-run-ends)). The
first 0.37 node to start replaces each flow type's registration; the host raises no `VERSION`. From then on, 0.36
nodes claim no more turns of the type, and a 0.36 worker over HTTP leases nothing until it restarts with 0.37
([changing a contract](../operations.md#changing-a-contract)). As for 0.35.0, every node must already run 0.34 or
later. 0.37 reads every flow state saved since 0.17. A run that ended before the upgrade, its last turn on a 0.36 node
during the upgrade included, has no `endedAt`; nothing fills it in. Record the contract snapshots of flows again with
`CICADA_UPDATE_CONTRACTS=true`: they show `"baseVersion": 2` and the field `endedAt`.

**`FlowState` gains a field.** A `FlowState` literal with all its fields adds `ended_at: None`, or `..`, and a pattern
that names every field adds `..`.

**A `ContainerRuntime` of your own implements `remove_network(name)`**, such as a test runtime or a wrapper of
`DockerRuntime`: a wrapper forwards it, and a test runtime that keeps no networks can answer
`Ok(NetworkRemoval::Absent)` ([write or wrap a runtime](../guide/containers.md#write-or-wrap-a-runtime)). A container
job's `networks` is new and empty by default: other jobs do not change.

**The agent types' contracts change once, in a rolling upgrade.** `AGENTS_VERSION` goes from 2 to 3, so the run and
container types' versions rise and the new nodes take them over; the new door type registers at the same version.
Record the contract snapshots of your agent types again with `CICADA_UPDATE_CONTRACTS=true`. A run saved before keeps
no network and no door until it ends, and a run checked before keeps its saved check. A rollback below 0.37.0 while runs
are under way cannot take the raised types back, as for any version raise.

**Agent runs need Docker 28 or later** on every daemon that runs agent containers. Each run in progress holds one
bridge network, so Docker's default address pools, about 30 networks, bound the runs one daemon runs at once unless the
operator widens them ([agent runs and their doors](../operations.md#agent-runs-and-their-doors)).

**A Claude Code run is refused without an LLM section** (`llm.missing`). With the ready-made `Catalog`, add the
[`llm` section](../guide/agents.md#the-llm-section). A host's own `RunPolicy` sets `Resolved.llm` for a `claudeCode`
spec with `ResolvedLlm::new(&llm_config, model, budget)`, which takes the spec's budget as its third argument, or
`None` for the section's default; the run checks it again (`llm.invalid`) and drops it for a `command` spec. Claude
Code runs could not reach the LLM before either, so no working run breaks.

**Host the doors and give the runs their secrets.** A host of Claude Code runs hosts `runs.door()` beside
`runs.containers()`, and gives every node that hosts the run or the door type its secret store with
`AgentRuns::with_secrets(Arc::new(FolderSecrets::new("/run/secrets")))`. Put the LLM's key in the store under the
catalog's `keySecret`, each MCP server's secret before runs ask for its tools, and create the catalog's egress network
on each Docker host. Without the store or a secret a Claude Code run ends `notStarted` (`door`); without the door type
each such run waits 2 minutes for a door that never ends. A host that watches its agent containers with an
`OrphanWatch` adds one of `DoorContainer<R>` with the prefix `<prefix>door-`.

**Rebuild the agent and door images together at 0.37.0**
([build an agent image](../guide/agents.md#build-an-agent-image)):

- The runner of an older agent image does not know the run file's `door` and ends every Claude Code run with a door
  `badInput` ("run.json does not match format 1: unknown field `door`").
- An agent image older than the door's MCP server runs Claude Code without the server `door`, so the run's tools are
  silently missing, and sets no proxy variable, so the agent reaches no host of its profile.
- A door image older than the door's `/mcp` refuses a `door.json` with `mcp` and exits 2, so a run with tools fails
  (`door`); one older than the app's tools refuses the server `app` over plain HTTP, so a run with app tools fails too.

**Rust code of agent runs.** Host code that builds `HarnessSpec::ClaudeCode` field by field adds its `budget` and
`server_tools` (`None` and an empty `Vec` for none). A `match` on `RunOutcome` meets `BudgetExceeded`, and one on
`EndReason` meets `Door` and `OutputsUnavailable`; both are `non_exhaustive`. Code that matches on `Refusal.rule` meets
`llm.missing`, `llm.invalid`, `llm.model`, `llm.serverTool`, `llm.budget`, `egress.name`, `egress.harness` (gone in
0.39.0), `egress.unknown`, `egress.invalid`, `tool.name`, `tool.harness`, `tool.unknown`, `tool.invalid`, `input.count`,
`input.outputs`, `input.path`, `input.missing`, `input.size`, `limits.input` and `trifecta`, which is the catalog's
last rule: a spec with both a bad model and the three marks is refused `llm.model`. A host's own policy that wants
profiles, server tools or tools sets `Resolved.egress`, `ResolvedLlm::server_tools`, `Resolved.tools` or
`Resolved.app`, and their marks in `Resolved.marks`, itself; `Resolved::new` sets none, and `Marks::check` runs the
rule. A policy that builds `Limits` with `Limits::new` gives 16 MiB of stored inputs.

**Every run writes its record.** Each agent run now writes `/cicada/run.json` under its outputs key in its check step:
a host that lists or counts a run's files sees one more, and a store that refuses the write ends the run `notStarted`
(`outputsUnavailable`). Outputs of runs from before 0.37.0 cannot be named as stored inputs. Nothing to do for an
existing catalog or spec: a mount's default mark `private` matters only beside a profile, a tool or a server tool,
which are new.

**A start with secret files no longer hangs.** On 0.28.1 to 0.36.3 a start of a long-running Docker container with
secret files could last until the container exited, and its actor could not stop it or enforce its deadline
meanwhile. 0.37.0 fixes it; nothing to change. A container actor stuck in such a start on an older node is freed only
when the container ends or the turn limit (35 minutes) passes.

## Upgrade to 0.36.3

Version 0.36.3 breaks no Rust code, and the guarantees do not change. It adds
[projections](../guide/core.md#projections-lists-for-a-screen) with their HTTP routes and commands, an agent run's
[transcript](../guide/agents.md#reading-a-transcript) and [changes](../guide/agents.md#the-changes-in-the-answer), and
the `door` command of `cicada-sandbox`, which no run starts yet.

**Migration 14 adds the tables of projections and is additive**: start new nodes first, then stop old ones, and do not
restart 0.36.2 nodes against the migrated schema. **Every node runs 0.36.3 before any node declares a projection**: an
older node deletes an actor without its projection rows, which then stay until a higher version of the projection
completes.

**The agent run and container types' contracts change once, in a rolling upgrade.** `AGENTS_VERSION` goes from 1 to
2, as the spec gains `changes` and `RunEnd` gains `changes`. The first 0.36.3 node to start replaces both types'
registrations; the host raises no `VERSION`. A run saved by 0.36.2 reads unchanged, as both fields are left out when
unset. Record the contract snapshots of the run and container types again with `CICADA_UPDATE_CONTRACTS=true`: their
version rises by one. `RunSpec`, `RunEnd`, `RunFile` and `RunnerEnd` are `non_exhaustive`, so Rust code compiles
unchanged.

**Rebuild agent images from 0.36.3** before a run asks for changes: an older runner refuses the `changes` field of
`run.json`, so such a run fails with `badInput`. Every checkout now runs git in a cleared environment, so an image's
system or user git config, such as Git LFS or `core.autocrlf`, no longer applies to `/work`
([the folders](../guide/agents.md#the-folders)).

**Stored logs of agent containers lose their `delta` lines.** From 0.36.3 the container actor of `runs.containers()`
and the archiver store the containers' logs without the stdout lines that are `delta` events. A log stored by 0.36.2
can still hold them, and stderr lines; the transcript reader never gives those from the store.

**`cicada-sandbox` has a second default feature, `door`** (`axum`, and `reqwest` on rustls with `aws-lc-rs`, whose
musl build compiles `aws-lc-sys`). A host that depends on `cicada-sandbox` with `default-features = false`, as
`cicada-agents` does, builds neither; one that wants the binary without the door turns on `cli` alone. `cicada-agents`
now depends on `axum`, for its transcript router.

## Upgrade to 0.36.1

Version 0.36.1 breaks no Rust code, and the store schema, the HTTP API and the guarantees do not change. It adds
[`cicada get tree`](../guide/app.md#command-line-and-terminal-ui), an OCI runtime per container
([`runtime`](../guide/containers.md#runtime-calls)) and per agent image
([the catalog](../guide/agents.md#the-run-spec-and-its-catalog)), and fixes opens of a new SQLite file at once.

**The agent run and container types' contracts change once, in a rolling upgrade.** `AGENTS_VERSION` goes from 0 to
1, as the resolved image gains the optional `runtime`. The first 0.36.1 node to start replaces both types'
registrations; the host raises no `VERSION`. From then on 0.36.0 nodes claim no more turns of these types
([changing a contract](../operations.md#changing-a-contract)). A run saved by 0.36.0 reads unchanged, as the field is
left out when there is none. Record the contract snapshots of the run and container types again with
`CICADA_UPDATE_CONTRACTS=true`: they gain the field `runtime`, and their version rises by one. `ContainerSpec`,
`ImageConfig` and `ResolvedImage` are `non_exhaustive`, so Rust code compiles unchanged.

**The ready-made actors' own timers leave no outcome when they end `done`**: the scheduler's `Tick`, the placement
pool's `Check` and each member's `Offer`, the node-down monitor's `Poll` and the container actor's `Poll`
([timers without outcomes](../operations.md#timers-without-outcomes)). No contract or type version changes. A timer
armed before the upgrade keeps its old retention until it fires.

## Upgrade to 0.36.0

Version 0.36.0 runs agents in containers ([ADR 0097](../adr/0097-an-agent-sandbox.md)): the binary of
`cicada-sandbox`, the new crate `cicada-agents` and the agent image ([run agents](../guide/agents.md)). The store
schema, the HTTP API, the guarantees and the contracts of the existing types do not change.

**It breaks Rust code in one place.** `cicada_sandbox::AgentEvent` gains the public field `cut`. A struct literal with
all its fields adds `cut: false`, or ends with `..` from another event. Code that reads events, or gets them from
`Sequence::stamp`, compiles unchanged.

**A reader keeps more events.** A known event kind whose fields do not match this version (a new `role`, `stream` or
`of`, a field of another type, a missing field) now decodes as `EventBody::Unknown` and encodes back as it came,
instead of failing. Code that treats `Unknown` as an error now sees these events too.

**A library user of `cicada-sandbox`** depends on it with `default-features = false`: the default feature `cli` builds
the binary's command line with `clap`.

## Upgrade to 0.35.0

Version 0.35.0 lets a flow run [remove itself](../guide/actors.md#removing-ended-runs) a set time after its end
([ADR 0101](../adr/0101-a-flow-run-removes-itself-after-a-time.md)), lets a host
[stream a container's log](../guide/containers.md#stream-a-log), and adds the crate `cicada-sandbox`. The store
schema, the HTTP API and the guarantees do not change.

**Every node and worker runs 0.34 before any runs 0.35.** A 0.33 node does not check the registered contract in its
claims ([ADR 0100](../adr/0100-a-version-per-type.md)), so it would keep claiming a flow type that 0.35 replaced.

**Every flow's contract changes once, in a rolling upgrade.** Cicada's base version of flows
(`cicada_actors::flow::FLOW_VERSION`) goes from 0 to 1, as the flow state gains `removesAt` and the messages gain
`Remove`. The first 0.35 node to start replaces each flow type's registration; the host raises no `VERSION`. From then
on, 0.34 nodes claim no more turns of the type, and a 0.34 worker over HTTP leases nothing until it restarts with 0.35
([changing a contract](../operations.md#changing-a-contract)). 0.35 reads every flow state saved since 0.17. A message
of 0.17 still in a mailbox fails its turn; a host `Continue` recovers the run.

**Record the contract snapshots of flows again** with `CICADA_UPDATE_CONTRACTS=true`
([contract snapshots](../guide/core.md#contract-snapshots)): they gain `"baseVersion": 1`, the message `Remove` and
the field `removesAt`.

**It breaks Rust code in two places.**

- A `FlowState` literal with all its fields adds `removes_at: None`, or `..`, and a pattern that names every field
  adds `..`.
- An exhaustive `match` on `FlowMsg` adds `FlowMsg::Remove`.

**Give a flow a keep only once every node runs 0.35.** A 0.34 host or worker does not know `Remove`. Runs that ended
before do not remove themselves: delete them once with the steps under
[removing ended runs](../guide/actors.md#removing-ended-runs), which skip every run whose saved `reply` route belongs
to a flow (`reply.run` is set).

**Older flow registrations need no new type name.** The base version takes over a flow registration of any earlier
release, also one of 0.17, so a flow type that moves to 0.35 needs neither the new type name nor the maintenance window
of the [0.18.0](#upgrade-flows-to-0180) and [0.32.0](#upgrade-to-0320) sections. Stop every node older than 0.34
before the first 0.35 node starts, as those do not check the registered contract in their claims, and read the
sections of every version you cross for the other types.
[The onboarding upgrade test](../../examples/tests/flow_onboarding.rs) takes over registrations of 0.17 and 0.34 and
finishes their runs.

**Container runtimes.** `ContainerRuntime::follow_logs` has a default that fails with `Unsupported`, so a runtime of
your own compiles unchanged; a wrapper around `DockerRuntime` forwards it
([write or wrap a runtime](../guide/containers.md#write-or-wrap-a-runtime)).

## Upgrade to 0.34.0

Version 0.34.0 gives actors [labels](../guide/core.md#label-an-actor)
([ADR 0098](../adr/0098-names-labels-and-parents.md)), filters the actor listings by them, adds
[child keys](../guide/core.md#a-key-for-a-child) ([ADR 0099](../adr/0099-a-child-key-from-a-parent-and-a-name.md)) and
gives each type a [version](../guide/core.md#change-a-type) ([ADR 0100](../adr/0100-a-version-per-type.md)).

**It breaks Rust code in four places.**

- `CreateOptions` is `#[non_exhaustive]`: `CreateOptions { pinned_to }` becomes `CreateOptions::new().pinned_to(node)`.
- `ActorRecord`, `ActorSnapshot`, `ActorView`, `ActorCreate` (built for `ActorSystem::complete_turn`),
  `CreateActorRequest` and `ActorCreateView` gain `labels: BTreeMap<String, String>`: add `labels: Default::default()`
  to a struct literal, and `..` to a pattern that names every field.
- `list_actors` and `list_actors_with_state`, on `ActorSystem` and `ActorClient`, take `impl Into<ActorFilter>`. A
  `&str`, `&String` or `String` still compiles; a call with another type that derefs to `str` (`&Arc<str>`,
  `&Box<str>`), or with `p.as_ref()` in generic code, adds `.as_str()` or `&*`.
- `TypeDef`, `TypeView` and `RegisterTypeRequest` gain `version` and `base_version`: a struct literal adds them. An
  exhaustive match of `RegisterContractResult` adds `Replaced`, and a pattern that names every field of its `Conflict`
  adds `reason` or `..`.

**Every node runs 0.34 before any type raises its version.** A 0.33 node does not check the registered contract in its
claims, so it would keep claiming a type that a newer version replaced. Raise a `VERSION` only once no 0.33 node or
worker is left. An actor pinned to a node whose type a newer version replaced waits until that node restarts with the
new code: its old node claims nothing of the type.

**Contract snapshots ask for a raised version.** `CICADA_UPDATE_CONTRACTS=true` no longer records a changed contract
at the same version: the snapshot test fails and says to raise `VERSION`. Raise it and keep the old state readable, or
give the type a new name and delete the old snapshot ([contract snapshots](../guide/core.md#contract-snapshots)).
Existing snapshots need no change. Flows and container jobs keep their hashes; their versions are `Flow::VERSION` and
`ContainerJob::VERSION`.

**Migrations 11, 12 and 13 are additive.** Migration 11 adds `actors.labels`, `{}` for every existing actor; 12 adds
the GIN index `actors_labels` on PostgreSQL and is empty on SQLite; 13 adds `actor_types.version` (1) and
`actor_types.base_version` (0). Start the new nodes first, then stop the old ones. A 0.33 binary refuses the migrated
database, so it cannot restart or roll back against it. On PostgreSQL, migration 12 builds the index inside its
transaction, not `CONCURRENTLY`: it holds writes to `actors` while it builds, one pass over the table, so plan for that
pause on a large table. While 0.33 nodes still run, they create actors without labels, so a child they create
inherits none, and their restart of an actor in one commit on PostgreSQL keeps the old life's labels.

**Upgrade servers before clients and workers.** A 0.33 server answers a `PUT /actors/{type}/{key}` with `labels` with
`400`, refuses a worker's report whose creates carry labels, and refuses a `PUT /types/{name}` with `version` or
`baseVersion`. It also ignores a `label` filter and lists every actor under the prefix: `ActorClient` refuses such an
answer and `cicada get actors --label` fails, but a hand-written caller checks the `Cicada-Label-Filter: applied`
header itself ([labels over HTTP](../guide/http.md#list-actors-with-their-state)).

## Upgrade to 0.33.3

Version 0.33.3 breaks no API, and the store schema, the HTTP API, the guarantees and the contracts do not change.
`ObjectOutputStore` makes fewer requests, as a value remembers each log's end, and gains `with_retention_days` and
`expire` ([share outputs between nodes](../guide/containers.md#share-outputs-between-nodes)). Give one store value, or
its clones, to the `LogArchiver` and the container actors of a node: a new value starts cold. The layout of
[ADR 0095](../adr/0095-an-object-store-layout-for-container-outputs.md) does not change, so 0.33.2 and 0.33.3 nodes can
share a prefix, the old ones at the old costs. An `expire` on a new node also removes old containers that old nodes
left.

## Upgrade to 0.33.2

Version 0.33.2 breaks no API, and the store schema, the HTTP API, the guarantees and the contracts do not change.
`cicada-containers` gains `ObjectOutputStore` behind the new features `objects`, `objects-aws` and `objects-azure`
([ADR 0095](../adr/0095-an-object-store-layout-for-container-outputs.md),
[ADR 0096](../adr/0096-a-create-only-check-for-object-output-stores.md)): container outputs on an object store that
several nodes share ([share outputs between nodes](../guide/containers.md#share-outputs-between-nodes)). A host that
turns on none of them builds as before. A host that moves from `FolderOutputStore` copies nothing: the outputs already
kept stay in the folder, the new store starts empty, and the `LogArchiver` stores each running container's log in it
from the start. Call `check_create_only` once at start, before the first write. With `objects`, object_store brings in
`humantime`, which `cargo deny` flags as RUSTSEC-2026-0542 only for wrapping chrono; Cicada's `deny.toml` accepts it.

## Upgrade to 0.33.1

Version 0.33.1 breaks no API, and the store schema, the HTTP API, the guarantees and the contracts do not change. Every
token of the command line (`--token`, `CICADA_TOKEN`, a context's token, a host's `default_token`) is trimmed, and a
blank one counts as none, so the next source applies; a blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as unset for
every command ([server and credentials](../guide/app.md#server-and-credentials)). A script that set
`CICADA_TOKEN="  "` while a context or the host gives a token now sends that token; before, it sent `Bearer   `, which
no server accepts. A token with whitespace at an end, such as the `\r` that `$(cat file)` keeps from a file with CRLF
line ends, now works; before, it failed with "invalid token".

## Upgrade to 0.33.0

**Version 0.33.0 breaks Rust code that builds `ActorRecord`, `ActorSnapshot` or `ActorView` by all their fields.**
Each gains `last_turn_at: Option<Timestamp>`, the time of the actor's last turn
([ADR 0094](../adr/0094-an-actor-keeps-the-time-of-its-last-turn.md),
[list actors with their state](../guide/core.md#list-actors-with-their-state)). Add `last_turn_at: None` to a struct
literal, and `..` to a pattern that names every field.

Schema migration 10 adds the nullable column `actors.last_turn_at`, with no backfill and no index. It is additive:
start the new nodes first, then stop the old ones. A 0.32 binary refuses the migrated database, so do not restart or
roll back 0.32 nodes against it. Until the old nodes stop, their turns leave the time as it was, and on PostgreSQL a
0.32 node's restart of an actor in one commit, such as a supervisor's, keeps the old life's time. Existing actors show
no last turn until their next turn after the upgrade.

The HTTP field `lastTurnAt` is additive for readers in both directions: old clients ignore it, and new clients read
an older server's missing field as `None`, which looks the same as an actor without a turn. Contracts and guarantees
do not change.

**A misused `give_back` now fails.** A flow cleanup's `Cleanup::give_back(id)` of a main entry `id` that is no
`take_permit` or `take_place` (a step, a sleep, a send to another actor) now fails the turn for good also when the
main journal holds an `{id}:release`; before, it returned `Ok` and hid the bug. Correct code, which pairs `give_back`
only with a `take_*` step of the same `id`, sees no change. A cleanup in progress that replays such a call fails for
good after the upgrade: the runner refuses it, so the run stays `cancelling` and does not end on its own
([cleanup recovery](../guide/actors.md#cleaning-up-after-a-cancel)). Fix the cleanup code, deploy it to every host and
worker of the type, then send the run a public `Continue`.

## Upgrade to 0.32.1

Version 0.32.1 breaks no API: `CommandContext::default_token` and `cicada_app::Exit` are additive, and the store
schema, the HTTP API, the guarantees and the contracts do not change. Two behaviours of `App` change:

- **An empty `RUST_LOG` no longer silences a node.** `RUST_LOG=` or a blank value now counts as unset for `serve` and
  `worker`, so the host's `App::log_default` or `info,sqlx=warn` applies. A node that should log nothing sets
  `RUST_LOG=off`.
- **Aliases and flags of host commands are checked.** A host command alias that is the name or alias of a built-in or
  another host command, a subcommand flag that two host commands share, or a subcommand flag or argument alias that is
  a reserved flag now fails every command line with exit code 2, `serve` included. The error names the command and the
  alias or flag: rename it before you deploy ([refused names and flags](../guide/app.md#commands-of-the-host)).

## Upgrade to 0.32.0

**Version 0.32.0 changes the contract of every flow type, once for two changes.** The flow state gains `rerun`, the
mark behind `Step::may_have_run` ([ADR 0092](../adr/0092-a-flow-step-knows-it-may-have-run.md),
[find or create](../guide/actors.md#find-or-create-in-another-system)), and each journal entry gains `at`, its time
([ADR 0093](../adr/0093-a-flow-journal-entry-keeps-its-time.md),
[a run's progress](../guide/actors.md#read-a-runs-progress)). Both are in the state schema, so every flow type's
contract hash changes; the test flow's becomes
`sha256:2b4dc7d869f2f5a751468f19f012cb4c142c7f01152def1209b1af94f2d45920`. Move each flow type once, for both changes.
Stored runs decode as before: a state without `rerun` reads false, an entry without `at` has no time, and both are
written back that way. The store schema, the HTTP API, the guarantees and the contracts of other types do not change:
there is no migration, and the store need not be deleted.

A node requires the exact registered hash ([changing a contract](../operations.md#changing-a-contract)):

- A 0.32 host refuses a flow type that an earlier release registered and fails to start with `ContractConflict`. So
  does a 0.32 worker over HTTP, which registers its contracts when it starts (`PUT /types/{name}`). Once 0.32 has
  registered the type, an older host or worker fails to start the same way.
- An old worker over HTTP that still runs after its type's registration was deleted or replaced gets
  `ContractMismatch` at its next lease request and stops.
- An old node on the store checks the hash when it starts, not at each claim: one still running keeps claiming runs of
  the type until it stops. Stop it before 0.32 registers the type, or `may_have_run()` cannot keep its promise.

For each flow type, choose one, or move it to 0.35.0, which takes the old registration over and needs neither
([upgrade to 0.35.0](#upgrade-to-0350)):

1. **A new type name.** Host the new code under a new name, such as `flows.onboarding-v2`, on 0.32 binaries, and start
   new runs there. Old binaries keep hosting the old name on the same store until its runs finish; 0.32 clients still
   read those states, without times. A 0.32 binary must not host the old name.
2. **A maintenance window.** Stop every host and worker of the type and export the runs you want to keep. Delete its
   runs (their children go with them), then its registration (`cicada delete type <name>`, refused while runs exist),
   and start the 0.32 hosts. To keep runs, create them again from their exported state, as in the
   [0.18.0 restore procedure](#upgrade-flows-to-0180). Create running and cancelling runs with `"rerun": true`: a run
   created again is a new life, which `may_have_run()` cannot see otherwise. Then send each running run a public
   `Continue`.

Flow code that drops steps which only recorded the clock, now that entries keep their time, keeps those steps while a
restored run holds them: changed flow code cannot replay a run. Runs under a new type name never saved them.

In Rust, a `FlowState` literal with all its fields adds `rerun: false`, a `JournalEntry` literal adds `at: None`, and a
pattern that names every field of an entry adds `..`. A test that compares an entry the runner wrote with a literal
includes its time.

**Pool steps change step ids.** The new `Step::take_permit`, `Step::take_place`, `Step::release` and
`Cleanup::give_back` ([permit pool](../guide/actors.md#permit-pool)) change no contract, but a flow that moves from the
hand-written request and wait to them changes its step ids, which a running run cannot replay: drain its running runs
or give it a new type name.

**`App` commands.** From 0.32.0 a host adds [commands of its own](../guide/app.md#commands-of-the-host). From now on, a
built-in command or global flag that a release adds is a breaking change for a host that uses its name, as that binary
then exits with code 2 on every command line; the changelog lists it.

The rest of 0.32.0 is additive: `ActorClient::wait_state`, `FolderOutputStore`, `FlowRun::start_child_in`,
`Cleanup::cancel_flow`, `FlowOutcome::run`, `Scheduler::slot` and `SLOT_HEADER`, `MemberSettings::with_probe_timeout`,
and `App::node_help`, `App::tokens_with` and `App::log_default`. `Permits::ensure` and `Placement::ensure` are additive
too, but a host that adopts them resets the pool's capacity or settings at every node start, so a rolling deploy
undoes an operator's `Resize` pause or `Configure` ([permit pool](../guide/actors.md#permit-pool),
[placement pool](../guide/actors.md#placement-pool)).

## Upgrade to 0.31.0

**Version 0.31.0 changes the contracts of `cicada.permits` and `cicada.placement`.** So that a flow run can hold a
permit and a place ([ADR 0091](../adr/0091-a-flow-as-the-caller-of-the-pools.md),
[permit pool](../guide/actors.md#permit-pool), [placement pool](../guide/actors.md#placement-pool)), each gains a
message (`AcquireWithReply`, `AskWithReply`), an answer kind (`cancelled`) and a state field (`replyRequest`), and
`messageType` becomes optional; the placement pool's `TellGone` changes the same way. The contract hashes become
`sha256:fe4129f0f45e3180c09a213fc756b3b99236bf1b34495620aa63efc9963a5d46` for `cicada.permits` and
`sha256:98521051861bc8f54686784f09fdae832f490aff7b5020c85362c3e67a387f83` for `cicada.placement`. Their type names
are fixed, so a cluster cannot host both versions: upgrade every host of these types in one maintenance window, as for
[0.28.1](#upgrade-to-0281). States saved by 0.30 decode unchanged.

- Where Rust builds a `PermitHolder`, `WaitingRequest`, `PlacementHolder`, `PlacementAsk` or
  `PlacementMsg::TellGone` by its fields, `message_type: "…".into()` becomes `message_type: Some("…".into())`, with
  `reply_request: None`. Code that reads `message_type` reads an `Option<String>`.
- Add a `Cancelled` arm to exhaustive matches on `PermitNoticeKind` and `PlacementAnswerKind`. Actors are never sent
  it.

Rolling back to 0.30 needs a maintenance window too: once a 0.31 node has registered these types, a 0.30 node refuses
them, as their contract hashes differ, whether or not a flow holds anything. A pool whose state holds a flow run's entry
(one without `messageType`) does not load on 0.30 at all, so let flows release or cancel first.

`Target::pinned_to` (a flow's pinned child, [sending to actors](../guide/actors.md#sending-to-actors)) is additive: the
flow state's contract does not change. The store schema, the HTTP API and the guarantees do not change either.

## Upgrade to 0.30.0

**`serve` requires auth** ([ADR 0090](../adr/0090-serve-requires-auth.md)). A binary that ran `serve` open now exits
with code 2 before it opens the store. Give the host's tokens with `App::tokens`, call `App::host_auth()` when a layer
of the host authenticates, or pass `--no-auth` / set `CICADA_NO_AUTH=true` where the API may be open, such as local
runs and tests. `--no-auth` next to `App::tokens` or `App::host_auth()` is refused, so a deployment cannot keep an
opt-out next to the host's auth. See [authentication](../guide/app.md#authentication).

**The tokens file is gone.** `--tokens-file` is an unknown flag, and a non-blank `CICADA_TOKENS_FILE` fails `serve`.
Move the lines into the host's config and pass them to `App::tokens`, or read the file in the host and pass its text.
The line format is unchanged.

**The sample image** no longer starts open: set `API_TOKEN`, `SAMPLE_TOKENS` or `CICADA_NO_AUTH=true`.

There are no schema, wire format or guarantee changes; nodes and clients can be upgraded in any order.

## Upgrade to 0.29.0

**Version 0.29.0 changes container contracts.** `ContainerMsg` gains `StartWithReply` and the container actor's state
gains `reply`, so the contract hash of every container job type changes. A node requires the exact registered hash,
so for each such type follow [Changing a contract](../operations.md#changing-a-contract): a versioned type name for
new runs while old actors finish on old hosts, or a maintenance window. Send `Remove` to a container actor before
deleting it, or its container stays. Owner types whose messages take a `ContainerEnded` do not change.

In Rust, add a `ContainerMsg::StartWithReply { .. }` arm to exhaustive matches on `ContainerMsg`, and `reply: None`
where you build a `ContainerState` by its fields; `ContainerState::new` needs no change.

Do not roll back to 0.28 while a container actor has a route: a 0.28 node refuses the job type, because its contract
hash differs, and even with a matching contract its decoder would ignore the `reply` field, so the end would go
nowhere.

**`App::on_start` and `App::task` take the node as an `Arc<dyn ActorApi>`** ([ADR
0086](../adr/0086-one-actor-api-for-start-up-code.md), [the actor
API](../guide/core.md#the-actor-api-of-start-up-code)), no longer as `&ActorSystem`; `App::http` keeps `&ActorSystem`.

- A hook that matched `CreateActorResult`, `SendResult` or `WatchResult` matches `bool`, `SendReceipt` and `bool`.
- A refusal, such as `NoSuchType`, is now an error: a hook that let it pass through `?` now stops the start.
- A call that is not on the trait, such as `system.now()`, goes through `system.store_node()`, which is `Some` on a
  node on the store: handle `None` or turn it into an error.
- A placement member's `member.run(system, ..)` becomes `member.run(node, ..)` with the node from
  `system.store_node()`.

The store schema and the wire formats do not change with this.

## Upgrade to 0.28.1

**Version 0.28.1 changes the contracts of `cicada.permits`, `cicada.placement`, `cicada.job-graph` and
`cicada.topic`.** Versions 0.27.1 and 0.28.0 were never tagged: 0.28.1 holds everything since 0.27.0. The pools and
the job graph keep the [headers of the request](../guide/actors.md#shared-conventions) they answer, and a topic
subscriber may give a [retry policy](../guide/actors.md#topic), so all four contract hashes change. Their type names
are fixed, so use one maintenance window for all four; do not upgrade them one by one. Stop every host of these
types, delete their actors and then their registrations, start the new hosts, and create the actors again. Topic
subscriber lists and pending `Publish` and `Deliver` messages are lost: subscribe again.

Schema migration 9 adds the `workers` table behind [`GET /workers`](../guide/http.md#run-a-worker-over-http). It is
additive: running 0.27.0 nodes keep working, so start the new nodes first, then stop the old ones. A 0.27.0 binary
refuses the migrated database, so it cannot restart or roll back against it.

- Add `headers: BTreeMap::new()` and `correlation_id: None` to struct literals of `WaitingRequest`, `PermitHolder`,
  `PlacementAsk`, `PlacementHolder` and `JobGraphState`, or build a run with `JobGraphState::new`.
- A literal `TopicMsg::Subscribe { subscriber }` becomes `TopicMsg::subscribe(subscriber)`, or adds `retry: None`. A
  `TopicState` literal adds `retries: vec![]`.
- Answers of the permit pool, the placement pool and the job graph now carry the correlation id of the request they
  answer, not that of the turn that sends them. A host that matched a grant to the `Release` that freed it by
  correlation id must match by request id instead.
- `ContainerSpec` gains `pull` and `sysctls`; `ContainerSpec::new` sets both defaults, and the default
  `PullPolicy::IfMissing` keeps the old behaviour.

## Upgrade to 0.27.0

**Version 0.27.0 changes every flow contract** ([ADR 0080](../adr/0080-flow-runs-end-with-an-output-or-a-failure.md),
[ADR 0081](../adr/0081-a-flow-run-as-the-target-of-a-request.md)).

- Every `Flow` impl adds `type Output`: write `type Output = ();` and keep `Ok(())`, or return a real result.
- `FlowState::new(input)` needs its output type pinned: `FlowState::<_>::new(input)`, or a typed binding. Code that
  reads a flow's state as `FlowState<I>` keeps working for `type Output = ()`; use `FlowState<I, O>` otherwise.
- A done run saved before 0.27.0 has no `output`, and decodes only when `null` fits the flow's new output type. A flow
  that now returns a real result, such as a `String`, cannot read its old done runs: delete them in the maintenance
  window, or use `Option<T>` as the output type.
- An exhaustive `match` on `FlowStatus` needs a `Failed` arm, and one on `FlowMsg` a `Start` arm. `FlowState` literals
  need `output`, `failure`, `reply` and `replied`, or `..FlowState::<_>::new(input)`.
- Upgrade every host and worker of a flow type before any caller sends `FlowMsg::Start`: an older node refuses it.
- Every flow type's contract hash changes, and nodes on the old code reject the new registration with a
  `ContractConflict`: follow [Changing a contract](../operations.md#changing-a-contract), with a new type name or a
  maintenance window.
- A flow-code error on the last attempt, or a permanent one, now ends the run `failed` after its cleanup. It no longer
  stays `running` for a public Continue, notifies no watcher and leaves no dead letter: a host that relied on that
  recovery should raise `Flow::retry`, and code that cleaned up after a failed run outside the flow can move into
  `on_cancel`, which now runs for failed runs too.

## Upgrade to 0.26.0

0.26.0 publishes no `cicada-tray` ([ADR 0082](../adr/0082-remove-the-tray.md)). A project that depends on it stays on
0.25.0, or removes the dependency and runs `cicada worker` as a process, controlled with `cicada`.
`App::on_worker_ready` and `WorkerReady` are removed: delete the calls. `App::type_names` is removed too: keep the list
of types you pass to `App::host` yourself. Nothing replaces Stop Now: a worker over HTTP drains for its grace period at
a stop.

To opt an existing internal network, such as a profile network, into `NetworkSpec::isolated`, first disconnect or
remove its containers and remove the network, then call `ensure_network` with `internal` and `isolated` both set:
Docker cannot change these flags in place, and `ensure_network` returns `Conflict` for the old network. A
`ContainerRuntime` of your own should honour `isolated` in `ensure_network` or return `Unsupported`.

`ReplyRoute<T>` leaves existing contracts as they are. Changing a port's field from `ReplyTo<T>` to `ReplyRoute<T>`
keeps saved `run` and `request` payloads readable as flow routes but changes the port's contract hash: follow
[Changing a contract](../operations.md#changing-a-contract) for that type, and send the actor form only once the port's
hosts and workers read the new field.

## Upgrade to 0.25.0

**Version 0.25.0 changes the contract of `cicada.placement`.** `PlacementMsg` gains `Duplicate` and the conflict mark
the optional `host`, the offer and the node gain the optional `resource` and the state gains `contested`, so the
[placement pool's](../guide/actors.md#placement-pool) contract hash changes. The type name
is fixed, so hosts with pools use a maintenance window: stop every host of the type, delete its pools and then its
registration, and start the new hosts, which create the pools again.

In Rust, add `hostname: None` to `NodeConfig` literals that do not end with `..NodeConfig::default()`, `host: None` to
`PlacementConflict` literals, `resource: None` to `PlacementMsg::Offer`, `PlacementNode` and `Capacity` literals
(prefer `Capacity::new`), `contested: vec![]` to `PlacementState` literals, and a `Duplicate` and a `Configure` arm to
exhaustive matches of `PlacementMsg`. `PlacementNoticeKind` is now `#[non_exhaustive]`, with the new kind `full`: a
`match` on it needs a wildcard arm. Drop a `NodeIdentity`
before loading its folder again: it now locks the folder, and a process that shares an identity folder with another on
the same machine fails with `IdentityErrorKind::Locked` until the other stops.

## Upgrade to 0.23.0

**Version 0.23.0 changes container contracts again.** `Start` and `EndTarget` gain the optional `progressType`, and
the [container actor's](../guide/containers.md#progress) state gains `progressSeq` and `progressHash`, so the contract
hash of every container job type changes. A node requires the exact registered hash, so for each such type follow
[Changing a contract](../operations.md#changing-a-contract): a versioned type name for new runs while old actors finish
on old hosts, or a maintenance window (stop every host of the type, delete its actors and then its registration, start
the new hosts). Send `Remove` to a container actor before deleting it, or its container stays. A target type changes
only when it adds a variant that takes a `ContainerProgress`. The state also gains `pending` and the phase
`collecting`, and `ContainerEnd` the optional `outputs`, so **an owner type whose messages take a `ContainerEnded`
changes its contract too**: follow Changing a contract for those types as well.

In Rust, add `progress_type: None` to every `ContainerMsg::Start` and `EndTarget` struct literal, such as in your
tests, and bind or ignore it (`..`) in exhaustive patterns. Add `progress_seq: 0, progress_hash: None` where you build a
`ContainerState` by its fields, with `pending: None` and `outputs_until: None`; `ContainerState::new` needs no change. Add `outputs: None` to
every `ContainerEnd` struct literal, and `Phase::Collecting` to exhaustive matches on `Phase`. A store of your own that
uses `check_container_name` and `clean_output_path` now refuses names over 200 characters and paths with a control
character. The store schema, the HTTP API, the ready-made actors' contracts and the guarantees do not change.

Containers removed before the upgrade get no [retention](../guide/containers.md#retention) due time: delete their
stored outputs yourself, or keep them.

**Do not roll back to 0.22 while a container actor with a store is collecting.** It saves states in the phase
`collecting`, which 0.22 cannot read.

## Upgrade to 0.22.0

**Upgrade every HTTP server before a worker runs a turn that calls `watch_existing`.** The remote turn report's watch
change then carries `"existing": true`, which a 0.21 server refuses as an unknown field, with the whole report. A 0.21
worker keeps working against a 0.22 server, and direct-store nodes of 0.21 and 0.22 can share a store.

Rust code that builds `WatchChange` or `WatchChangeView` field by field adds `existing: false`; exhaustive patterns
bind or ignore it. There is no store migration and no contract hash change. `DockerRuntime::connect()` now also finds
Docker through the CLI's context ([Connect to Docker](../guide/containers.md#connect-to-docker)): a host that relied on
`connect()` failing without `DOCKER_HOST` or a local socket now connects, or fails with `Other` for a TLS context.
`logs` and `logs_since` of a container whose log cannot be read (Docker's log driver `none`) fail with `Unsupported`
instead of `Other`: code that matched `Other` for this case matches `Unsupported`.

## Upgrade to 0.21.0

**Version 0.21.0 changes container contracts.** `ContainerEnd` gains the field `kind`, so the contract hash of every
[container job type](../guide/containers.md#define-a-job), and of every type whose messages take a `ContainerEnded`,
changes. A node requires the exact registered hash, so for each such type follow
[Changing a contract](../operations.md#changing-a-contract): a versioned type name for new runs while old actors finish
on old hosts, or a maintenance window (stop every host of the type, delete its actors and then its registration, start
the new hosts). Send `Remove` to a container actor before deleting it, or its container stays.

In Rust, add `kind` to every `ContainerEnd` struct literal (`kind: None`, or the kind of a `failed` end), such as in your
tests, and bind or ignore it in exhaustive patterns. Code that told failures apart by the reason text can match
[`kind`](../guide/containers.md#the-end) instead; an end saved before 0.21.0 has none. `ErrorKind` gains
`Unsupported`, which the trait's defaults now return: code that read `Other` from them as "unsupported" must match
`Unsupported`. A start refused with `InvalidSpec` now ends the container at once, and one refused with another kind
ends it `runtimeEnded` on Docker, where 0.20.8 retried the start. The store schema, the HTTP API, the other ready-made
actors' contracts and the guarantees do not change.

## Update dependencies for 0.20.6

Run `cargo update` in your project and resolve any dependencies that conflict with the
[new floors](install.md#dependencies-and-lockfiles). The `schemars` 1.2.3 floor changes key order in contract texts
served by `GET /types` and in `docs/openapi.json`. Parsed contract JSON and actor contract hashes stay the same.
Tests that compare raw contract text may need new expectations; `cicada_test::assert_contracts_match` still compares
contract hashes. The store schema and guarantees are unchanged.

## Upgrade to 0.20.0

**Version 0.20.0 requires stopping old direct-store runtimes.** Migration 8 adds nullable `actors.pinned_to` and the
partial index `actors_pinned_due`; existing actors are unpinned. Before the first 0.20 node opens the store, stop
every older node and worker that opens it directly, including 0.19 runtimes. An already-running old claimer ignores
pins, and an old binary refuses the migrated database. Do not mix old and new direct-store runtimes or roll back
against schema 8
([ADR 0052](../adr/0052-actor-placement-by-claim-owner.md)).

Upgrade all HTTP servers before a client or worker sends `pinnedTo`: 0.19 servers reject unknown request fields.
A 0.19 worker over HTTP still works against a 0.20 server, which filters leases by the worker's id, but cannot create
pinned actors. Assign [stable, unique executor ids](../operations.md#deploying) before creating pinned work.

Rust's `ActorCreate`, `ActorRecord`, `ActorSnapshot`, `CreateActorRequest`, `ActorCreateView` and `ActorView` gain
`pinned_to`. Add `pinned_to: None` to struct literals that should remain unpinned; bind or ignore the new field in
exhaustive patterns. Existing create methods remain unpinned; the [options variants](../guide/core.md#pin-an-actor-to-an-executor)
choose placement. No actor contract hash changes.

## Upgrade flows to 0.18.0

**Every flow contract changes; the store schema and other types' contracts, including the event, do not**
([ADR 0044](../adr/0044-flow-requests-waits-and-cancellation.md)). A 0.18.0 host refuses a flow registration from
0.17 with `ContractConflict`; a 0.17 worker leasing the new type is refused with `ContractMismatch`.
Choose one deployment, or move the type to 0.35.0, which takes the 0.17 registration over
([upgrade to 0.35.0](#upgrade-to-0350)):

1. **New type names.** Keep pinned 0.17 binaries hosting the old flow names until their runs finish. Host new code
   under new names, such as `flows.onboarding-v2`, on 0.18.0 binaries sharing the store. Every co-hosted type must
   still match its registration. Renaming inside an upgraded binary alone does not keep the old runs working.
2. **Drain and reset.** Stop starting runs; let existing runs finish and archive what you need. Stop all hosts and
   workers of the type, delete its runs, delete its registration, then start 0.18.0 hosts. Deleted journals are gone.

The wire now reserves Reply/Cancel messages, cancelling/cancelled statuses, send/wait entries, kept replies and a
cleanup journal. Only steps, sleeps and sends execute in 0.18.0. Exhaustive matches on `FlowMsg`, `FlowStatus` or
`JournalEntry` need the new variants; `FlowState` literals need `replies` and `cleanup`, or `..FlowState::new(input)`.

Saved 0.17 progress decodes with empty new lists; that **does not make registrations compatible** or provide a
migration utility. Restoring exported progress at the same address is a host-specific procedure for the **same job**:

1. Quiesce all producers and workers. Verify the backup, typed decoding and core state limits before deleting anything.
2. Clear an armed id whose message no longer exists. Preserve journal entries and saved results.
3. Restore pause flags, watches and child topology deliberately; deleting a run also removes its children.
4. Restore the run and send a public Continue to each running run when ready to resume.

A restored run has a new instance identity and mailbox: pending messages are lost, and an uncommitted external step
may repeat with its old key. Do not reuse its address for a different job.

Later reply-wait, timeout, join, cancellation and cleanup features are intended to keep the reserved contract.
Equal hashes therefore cannot prove feature support: upgrade **every host and worker of a flow type** before enabling
new flow code or newly supported messages, or use a new versioned type name. A 0.18.0 host permanently refuses Reply,
Cancel, cancelling runs and replay of saved requests/waits.

## Enable flow replies in 0.18.1

No store schema or flow contract hash changes. `Step::request`, `Step::wait` and `ReplyTo::send` now support a single
reply wait without a timeout. Upgrade **every host and worker of the flow type** before deploying flow code that
requests, or use a new type name: 0.18.0 permanently refuses Reply and cannot replay a saved request despite equal hashes.

A reply refused by 0.18.0 must be sent again by its target after upgrading. Dead-letter redrive sends as the dead
letters actor, so the run ignores it. A run stalled at a saved request recovers with public Continue after upgrading.
Adding `ReplyTo<T>` to a target's message changes that target's contract: follow
[Changing a contract](../operations.md#changing-a-contract).

## Enable flow wait deadlines in 0.18.2

No store schema or flow contract hash changes. Upgrade **every host and worker of the flow type** before enabling
`Step::wait_timeout`, or use a new type name: 0.18.1 cannot replay timed waits and permanently refuses replies that
would close them. The target must resend such a refused reply after upgrading; dead-letter redrive has the wrong sender.

Keep existing waits on their original helper. Switching a saved wait between `wait` and `wait_timeout` permanently
fails replay; drain those runs or introduce deadlines only in new runs. Changing a timed wait's timeout leaves its
saved deadline intact. See [request and wait rules](../guide/actors.md#requests-and-reply-waits) for ordering and recovery.

## Enable flow joins in 0.18.3

No store schema or flow contract hash changes. Upgrade **every host and worker of the flow type** before joining more
than one request or using a first wait, or use a new type name: 0.18.2 cannot replay these joins and permanently
refuses replies that would close them, despite equal hashes. The target must resend refused replies after upgrading;
dead-letter redrive has the wrong sender.

A one-request all join is the matching single wait: `wait` and `wait_all` replay each other's entries, as do
`wait_timeout` and `wait_all_timeout`. 0.18.2 runs both pairs; 0.18.1 runs only the untimed pair. Keep each running
join's list, order, all/first mode and deadline presence stable; drain old runs or change joins only for new ones.
See [join rules](../guide/actors.md#joins-waiting-for-several-replies) for results, limits and cleanup.

## Enable flow cancellation in 0.18.4

No store schema or flow contract hash changes. Upgrade **every host and worker of the flow type** before sending
`FlowMsg::Cancel`: 0.18.3 refuses it permanently despite equal hashes, leaving the run running. After upgrading,
send a new Cancel, retry the failed message or redrive it from dead letters: Cancel accepts any sender. Always read
the run's status to confirm the outcome; a failed send or lost commit answer does not prove cancellation.

0.18.4 runs no cleanup: requests, children and external resources keep running. 0.18.5 does not clean up runs already
cancelled by 0.18.4. See [cancelling a run](../guide/actors.md#cancelling-a-run) for control boundaries and recovery.

## Enable flow cleanup in 0.18.5

No store schema or flow contract hash changes. Cancel now commits `cancelling`; later turns run `Flow::on_cancel`
and only its success commits `cancelled`. Wait for that status to confirm completion.

Upgrade **every host and worker of the flow type**, all with the same `on_cancel` code, before cancelling runs that
need cleanup. A 0.18.4 node, or a binary with the default empty hook, marks them cancelled without your cleanup despite
equal hashes. Those runs are never cleaned up later. Drain cancelling runs before changing cleanup code, or use a
new flow type name.

0.18.4 also permanently refuses every message to cancelling runs, including cleanup replies. After upgrading,
public Continue resumes cleanup but cannot recover a refused reply: its target must reply again, or the application
needs a timeout or another recovery path. See [cleanup rules](../guide/actors.md#cleaning-up-after-a-cancel).
