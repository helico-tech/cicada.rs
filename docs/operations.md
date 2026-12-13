# Operate Cicada

Use this runbook to size a deployment and diagnose a running system.
For version changes use [the upgrade procedure](how-to/upgrading.md); for exact flags use [CLI help](reference/cli.md).

## Sizing

| Resource | Starting point | Watch for |
| --- | --- | --- |
| Turn concurrency | 16 per node | Lag for busy types; slow dependencies |
| PostgreSQL pool | At least concurrency + 4 (default 20) | Renewal delays from connection starvation; the start warning “The PostgreSQL pool has N connections, fewer than the M this node needs” |
| PostgreSQL connections | Sum node pools plus up to 2 listener/probe connections per node | Server `max_connections` |
| Lease TTL | 30 s, heartbeat every 10 s | Recovery speed versus tolerance of pauses |
| Maximum turn | 15 min, overridable by type | Timeouts and blocking handlers |
| Request body | 1 MiB default | Many large JSON requests exhausting memory |

Bound HTTP concurrency as well as bytes: parsing a body into JSON can take roughly 90 times its byte size for a list
of tiny values. Remote completion reports contain **all** effects and state, so size their limit for the whole turn.
Use `spawn_blocking` for blocking work; blocked tokio threads also stall heartbeats.

SQLite has one writer and belongs on local disk, on one host. Use PostgreSQL for multiple hosts.
[Store configuration](reference/stores.md) covers timeouts, WAL and TLS.

## Deploying

1. Build a host with the store feature and actor types it needs.
2. Set the same retention and claim limit on every node sharing the store.
3. Protect the HTTP API: `serve` requires auth. The host gives scoped tokens with `App::tokens`, or calls
   `App::host_auth()` for a layer of its own ([App](guide/app.md#authentication)). Use `--no-auth` only on a trusted
   machine, never beyond loopback.
4. Configure readiness, process liveness and a sufficient stop timeout.
5. Start the host and check contract registration, readiness and message lag.

```sh
myapp serve --store "$DATABASE_URL" --listen 0.0.0.0:8080 --concurrency 32
myapp worker --store "$DATABASE_URL" --types billing.invoices
# Alternative worker without database credentials:
myapp worker --server https://actors.internal --types billing.invoices
```

The first command assumes the host gives `App::tokens` or has its own layer with `App::host_auth()`. Without either,
`serve` exits with code 2 before it opens the store; with `--no-auth` it runs open and warns in the start log, which
always says how the API is protected. A deployment that still sets `CICADA_TOKENS_FILE` fails to start until the
variable is removed and its lines go to `App::tokens` (the tokens file is gone since 0.30.0). The OpenAPI document
(`GET /openapi.json`, [docs/openapi.json](openapi.json)) names the scope of every route from the same table the check
uses, so a client or a proxy rule can be derived from it.
`serve --types none` serves without running turns. A worker serves no HTTP and has no readiness endpoint.
See [App](guide/app.md) for mode selection and startup errors.

The [sample image](../sample-service/Dockerfile) contains both sample binaries. With it built and the target API
reachable, override the entrypoint to run its executor as an HTTP worker. Disable the image's health check, which
asks a server's `/ready`; this worker serves no HTTP:

```sh
docker run --entrypoint /usr/local/bin/cicada-sample-executor --no-healthcheck \
  -e CICADA_TOKEN="$TOKEN" cicada-rs-sample \
  worker --server http://actors:8080 --types e2e.counter --node-id worker-1
```

In Compose, set `entrypoint: ["/usr/local/bin/cicada-sample-executor"]`, supply `worker --server ...` in `command`, and
use `healthcheck: { disable: true }`. Pass the client token through `CICADA_TOKEN`; `API_TOKEN` or `SAMPLE_TOKENS`
protects a served sample API, and a sample `serve` needs one of them or `CICADA_NO_AUTH=true`. The executor creates no
singletons or watches; [bootstrap the workload separately](guide/app.md#sample-service), or run the default binary as
`worker --server`, which runs its start hook over HTTP (from 0.29.0).

Pass an explicit `--server`: it overrides the image's `CICADA_STORE`, while `CICADA_SERVER` alone loses to that
store default. Supplying both `--store` and `--server` is a usage error. SIGTERM drains the worker and exits 0;
allow its configured grace period and cancellation time. Its id is trusted metadata, not proof of one physical
process. The image's `VOLUME /data` still creates an anonymous volume even without a database mount; the HTTP worker
never writes to it. Remove that volume with `docker rm -v` when removing the container.

Executors that own pinned actors need stable ids, unique among live nodes and workers: set `--node-id` or
`CICADA_NODE_ID` in App, `NodeConfig::node_id` in an embedded node, or `WorkerConfig::worker_id` in a worker. A random
id after a restart leaves existing pins waiting. Labels and host names do not select placement.

### Shutdown and probes

Serve handles SIGTERM/SIGINT in this order: stop claims and set `Stopping` for the app's background tasks, drain/cancel
turns while the tasks end within the same grace period (then they are aborted), drain HTTP (up to 5 s), close store.
Default turn grace is 30 s and cancellation timeout 5 s. Give the platform more than their sum plus HTTP drain,
for example 45 s. A forced kill uses up lost claims and delays recovery until lease expiry. A
[background task](guide/app.md#run-it-as-a-binary) that ends before the stop makes the process exit with code 1:
let the supervisor restart it.

Use `/ready` for readiness: 200 when the node runs and reaches the store, 503 during outage/stop.
Keep liveness independent of the database, so an outage does not restart every node.
Embedded hosts stop the node inside axum’s shutdown future, then close the store or explicitly bound streams.
See [HTTP lifecycle](guide/http.md#run-it-in-an-axum-service).

For a host that owns child processes, close admission and stop and reap those children while the node, pump
and store still run. Deliver their last observations, then stop the node, stop and join the pump, and close the
store. The [pinned-process demo](../examples/examples/pinned_process.rs) uses `run_host` to follow that order even
when its work returns an error. Its resource cleanup has a five-second budget; it names unconfirmed exits and
undelivered observations and exits with a failure if cleanup is incomplete. Budget additional time for the node's
stop and store close. Kill-on-drop is best effort: abrupt host death may leave an orphan. The demo's inert child
exits when stdin closes; arbitrary programs need their own cleanup policy.

`Store::close` has no deadline: PostgreSQL waits for borrowed connections; SQLite waits for its writer, but not reads.
A host may time it out and call it again: the store stays closed and the next call resumes cleanup. Cancellation
leaves no background cleanup task, so call close again or drop the last store handle. The
[architecture](architecture.md#design-notes) defines the close contract and driver/runtime limits.

### Streams and proxies

For `GET /changes`, disable buffering/compression and use idle/response timeouts above 15 s.
Limit concurrent subscriptions in the host/proxy. Browser EventSource uses cookies rather than custom authorization
headers. A store close ends streams; node stop alone does not. App bounds the drain for you.

`GET /projections/{name}/changes` is an open stream too, behind the same proxy rules. Unlike `GET /changes`, stopping
the node ends it, at the start of the stop, so `serve`'s drain does not wait for it; the browser connects again, to
another node behind the balancer. An agent run's transcript route, `GET /agent-runs/{type}/{key}/transcript`, which a
host merges ([a transcript over HTTP](guide/agents.md#a-transcript-over-http)), is one more.

### Changing a contract

From 0.34.0 a type has a version ([ADR 0100](adr/0100-a-version-per-type.md)). A node starts with the registered
contract, or with a higher version, which replaces the registration; a lower version, or another contract at the same
version, fails its start with `ContractConflict`. Even a field added with a serde default changes the contract.
Snapshot the contract and check old state samples before deployment. Descriptions do not affect hashes; schemars
upgrades can. Adding a `ReplyTo<T>` field to a target actor's message changes that target's contract like any other
field.

| Strategy | Procedure |
| --- | --- |
| Raised version | Change the type and raise its `VERSION`; start nodes with the new code (the first start replaces the registration), then restart or stop the old ones |
| New type name | Add `billing.v2.invoices`, switch new senders, let old actors finish or explicitly migrate them |
| Maintenance window | Stop all hosts/executors of the type; back up/export as needed; delete its actors, then registration; start new hosts |

A raised version is the first choice when the new code reads every state and message older versions stored: the raise
promises that ([change a type](guide/core.md#change-a-type)). After the replace, older nodes finish the turn they run,
claim nothing more of the type and go on with their other types. Workers over HTTP with the old contract lease
nothing, of any of their types, until they restart with the new code. Messages of the type wait while no executor with the registered
contract runs, and an actor pinned to a node waits until that node restarts with the new code. `cicada get types`
shows the registered version.

- **No way back.** Going back to a lower version after a higher one ran is refused at the start; it needs a backup.
- **A change the new code cannot read**, or a flow whose steps change order or id, still needs a new type name or a
  maintenance window.
- **Every node runs 0.34 or later before any type raises its version**: a 0.33 node does not check the registered
  contract in its claims.

`DELETE /types/{name}` refuses while actors exist. Deleting an actor also removes descendants, purges its mailbox and
notifies watchers: plan for those effects before resetting. A type gaining watch variants, or a new Failed cause,
changes watcher contracts too. [Upgrading](how-to/upgrading.md) has the version-specific procedures.

## Upgrading

Follow [Upgrade Cicada](how-to/upgrading.md) for every version crossed.
Store opening applies missing migrations; it refuses a newer schema. Only additive migrations permit already-running
old nodes to continue. Start new nodes first for an additive migration, then stop old ones; do not restart/roll back
old nodes against the migrated schema. A non-additive migration requires stopping all old nodes first.
Upgrade nodes before clients unless the release requires coordinated replacement.
Version 0.28.1's schema 9 only adds the `workers` table and is additive: start new nodes first, then stop old ones,
and do not restart 0.27.0 nodes against the migrated schema. The worker list is not a liveness signal for alerts; the
node-down monitor still watches nodes only.
Version 0.33.0's schema 10 only adds `actors.last_turn_at` and is additive: start new nodes first, then stop old ones,
and do not restart 0.32 nodes against the migrated schema. Turns on old nodes leave the time of the last turn as it was.
Version 0.34.0's schemas 11 to 13 add `actors.labels`, on PostgreSQL the GIN index `actors_labels`, and
`actor_types.version` and `actor_types.base_version`; all are additive: start new nodes first, then stop old ones,
and do not restart 0.33 nodes against the migrated schema. On PostgreSQL migration 12 holds writes to `actors` while it
builds the index, one pass over the table. Children that old nodes create inherit no labels, and an old node's
in-place restart on PostgreSQL keeps the old life's labels. Every node runs 0.34 before any type raises its version;
follow the [0.34.0 procedure](how-to/upgrading.md#upgrade-to-0340).
Version 0.36.3's schema 14 adds the tables `projections`, `projection_sources` and `projection_rows`; it is additive:
start new nodes first, then stop old ones, and do not restart 0.36.2 nodes against the migrated schema. Every node runs
0.36.3 before any node declares a projection, as an older node deletes an actor without its projection rows; follow
the [0.36.3 procedure](how-to/upgrading.md#upgrade-to-0363).
Version 0.20.0's schema 8 requires draining every old direct-store node and worker before migration; old claimers
ignore pins. Follow the [0.20.0 procedure](how-to/upgrading.md#upgrade-to-0200).
Version 0.21.0 changes the contract of every container job type and of every type that takes a `ContainerEnded`;
follow the [0.21.0 procedure](how-to/upgrading.md#upgrade-to-0210).
Version 0.25.0 changes the contract of `cicada.placement`, whose fixed type name needs a maintenance window; follow
the [0.25.0 procedure](how-to/upgrading.md#upgrade-to-0250).
Version 0.31.0 changes the contracts of `cicada.permits` and `cicada.placement`, whose fixed type names need one
maintenance window; follow the [0.31.0 procedure](how-to/upgrading.md#upgrade-to-0310).
Version 0.32.0 changes the contract of every flow type once; move each type to a new type name or through a
maintenance window, following the [0.32.0 procedure](how-to/upgrading.md#upgrade-to-0320).
Version 0.35.0 has no migration. It raises Cicada's base version of flows, so the first 0.35 node replaces the
registration of every flow type in a rolling upgrade; every node and worker runs 0.34 first. Give a flow a keep only
once every node runs 0.35; follow the [0.35.0 procedure](how-to/upgrading.md#upgrade-to-0350).
Version 0.37.0 has no migration. It raises Cicada's base version of flows again, so the first 0.37 node replaces the
registration of every flow type in a rolling upgrade, and older nodes stop claiming flow turns. It also raises the
agent types' version, and agent runs need Docker 28; follow the [0.37.0 procedure](how-to/upgrading.md#upgrade-to-0370).

## Releasing

Follow [Release Cicada](how-to/releasing.md). The local gate checks a pinned commit and publishes its immutable tag
and GitHub Release. Pushes and tags start no automatic Actions; Linux CI is available manually.

## On call

Start with `health`, `get nodes`, `get turns`, `get outcomes --status failed`, and `stats --prefix TYPE/`.
Stats scans rows under the prefix: avoid frequent unfiltered polling on large stores. The ready-made actors' own
timers leave no outcome when they end `done` ([timers without outcomes](#timers-without-outcomes)).

To see one piece of work at once, `cicada get tree ADDR --root` (from 0.36.1) prints the whole tree it belongs to, from
the top actor down, with the given actor marked `◀`; add `-o json` to feed it to a script. The tree is read one actor at
a time, so it is a snapshot over many reads: an actor created during the walk may be missing, and one deleted shows as
`(gone)`.

| Symptom | Check | Action |
| --- | --- | --- |
| Every node unready, HTTP 503 | Store connectivity/pool | Restore the store; nodes retry automatically |
| Mailbox grows | Hosted types, paused flag, pin, turn duration, concurrency | Resume or add eligible capacity; [check the pinned owner](#pinned-actors-that-wait) |
| Process run shows `NeedsReconciliation` | Old host process, restart or another live host sharing the node id | [Check and clean up the outside process](#process-runs-needing-reconciliation), then explicitly replace the run if needed |
| Every message fails as state | Stored shape versus decoder | Restore compatibility/defaults or migrate data |
| `claim limit: N lost claims` | Node crashes, pauses, blocked handlers, uncertain commits | Fix cause, then retry selected messages |
| Failures under a type | `cicada stats --prefix TYPE/` for the count still visible (`-` or `null` when an older server omits it); `cicada get outcomes --status failed --prefix TYPE/` for each one | Fix the cause, then retry or redrive the failed messages; the count drops as outcomes expire |
| Failed send at commit | Target exists, child-parent/control conflicts | Repair the target/configuration before retrying |
| Timer chain stopped | Cancelled/purged/exhausted timer | Scheduler: Start; debounce/batcher: Flush; flow: Continue to recover, or `FlowMsg::Cancel` to end the run |
| Heartbeat watch stays alive without an alarm | `armed` timer missing/failed, target type/instance and outcomes | Fix the cause; send `HeartbeatWatchMsg::Rearm` at the original deadline. Retry/redrive copies are ignored; Beat claims new activity. See [heartbeat recovery](guide/actors.md#heartbeat-watch) |
| No node-down alerts | Monitor exists, pending `Poll`, `lastProblem`, `lastCheckedAt`, topic/subscribers and monitor failures | Fix the cause; recreate a missing topic and subscriptions, then send `NodeDownMonitorMsg::Rearm`. See [node-down alerts](#node-down-alerts) |
| Placement alert `silent` or `conflict` | The pool's state: the node's `heardAt`, `instance` and `conflict`; the member's logs and probe | A machine that will not return: `Gone` once it is silent; a conflict: one node id per machine. See [placement pool](guide/actors.md#placement-pool) |
| Flow run parked for long | Untimed open wait as last journal entry, `armed: null`; target mailbox/state | Have targets send missing replies through their saved routes, or delete the run; Continue only parks it again |
| Flow join has only some replies | Open wait names several requests; `replies` holds a subset | Find the missing targets; a timed join keeps partial results when its timeout decision commits. Replies to closed joins are ignored |
| Flow wait past deadline | Paused run or cancelled/purged/failed deadline Continue | Resume / send public Continue to decide timeout; a reply handled first can still win |
| Flow Cancel/cleanup message failed | Older-host refusal or known rejected commit | Reread status. Upgrade all hosts/workers; resend Cancel to a running run, Continue to resume cleanup. A refused cleanup reply needs its target to resend |
| Flow stuck in cancelling | Failed/purged/exhausted cleanup Continue, or an open cleanup wait | Fix the cause and send public Continue to replay cleanup. Another Cancel does nothing; a parked cleanup needs its reply |
| Supervisor gave up | Child entry, state, restart limit | Correct the entry/deployment; send Start |
| HTTP worker stops | `stopped()` error; auth, route versions, response format | Fix fatal source/protocol problem before restarting |

For failures beyond outcome retention, host [dead letters](guide/actors.md#dead-letters) and explicitly set a watch.
Watch their mailbox too: notifications can queue up. A notification that fails does not notify another watcher.

### Timers without outcomes

From 0.36.1 the ready-made actors' own timers leave no outcome when they end `done`: the placement pool's `Check` and
each member's `Offer`, the scheduler's `Tick`, the node-down monitor's `Poll` and the container actor's `Poll`. A failed
one is listed as before, and a retried copy keeps the timer's retention. `get message ID` and `get caused ID` answer not
found for a hidden timer, so a trace up from what it caused stops there: from a scheduled `Run`, a pool's `Alert` or
grant `Notify`, a container's progress, end or flow reply, or a `NodeDown`. The caused message itself is listed.
`Run`, a debouncer's or batcher's `Flush`, a heartbeat watch's `Expire` and a flow's `Continue` stay listed: each comes
once per thing that happens, and is what you trace.

A problem inside a timer's turn that ends `done` does not show as a failed timer. It shows in what the turn causes or in
the actor's state: a container runtime error in the container actor's `errors` and its end, a node-down read problem in
the monitor's `lastProblem`, a node marked silent in the pool's state and its `silent` alert.

- Timers armed before the upgrade keep their old retention until they fire.
- The store still keeps a minimal record of each hidden timer for its retention period (the dedup window); no command
  shows it.

### Pinned actors that wait

Read the actor's `PINNED-TO` / `pinnedTo` and inspect its mailbox:

```sh
actor=reports/host-a
cicada get actor "$actor" -o wide
cicada get mailbox "$actor"
cicada get nodes
```

The chosen owner must poll that type. A node row can help find it, but a live heartbeat proves neither eligibility nor
polling. Workers over HTTP have no node row, but `GET /workers` shows when each last asked for work, which tells an
owner that is away from one that finds no work; it does not prove eligibility either. Other owners leave the work
pending without new attempts, lost claims, failures or automatic reassignment. Start the owner with its original id and
the needed type. From 0.34.0 the owner must also hold the type's registered contract: after a newer
[version](#changing-a-contract) replaced it, compare `cicada get types` with the owner's code and restart the owner
with the new code.

To change a pin, first plan for the actor's state and pending work: delete and recreate is a new life, and deletion
purges its mailbox and removes descendants. A repeated create cannot move it. Pause, purge, cancel and delete can
still be issued through any node; their [destructive effects](#destructive-controls) are unchanged.

### Process runs needing reconciliation

Run exactly one [process host](../examples/src/pinned_process.rs) per stable node id. On restart, its fresh epoch
marks old nonterminal runs `NeedsReconciliation`; a second live host with the same id can mark them too. The new
host neither adopts a stored PID nor stops or restarts those runs. Check whether the old process still exists and
verify or clean it up outside Cicada. Only then delete the actor with the ordinary delete; if work is still needed,
explicitly create a replacement under a new, never-used key. No command or late observation clears the uncertain
status, and nothing replaces the run automatically.

For a run still owned by its original host, send `RunMsg::Stop` and see a terminal observed status before deleting
it. Deleting the actor does not stop its child and proves no cleanup; the live host still owns the child and keeps
its slot for the host's whole life, even after exit. [The design guide](guide/design.md#work-with-outside-systems)
explains the host-lifetime limit.

### Containers and Docker placement

Every node that can claim a [container actor](guide/containers.md#the-container-actor) must reach the same Docker
daemon. When only some nodes do, host the job's type only there, or pin its actors to them with
`CreateOptions::pinned_to`. A node that reaches another daemon sees the container missing and ends it `failed`, or
creates a second one there; the actor cannot tell. A `FolderOutputStore` root is written by one process: keep it on one
node, host or pin there the container actors that write it, and run their log archiver there. A root on a mount shared
by several nodes is not supported ([keep outputs in a folder](guide/containers.md#keep-outputs-in-a-folder)). From
0.33.2 an `ObjectOutputStore` on an object store that every node reaches has no such limit
([share outputs between nodes](guide/containers.md#share-outputs-between-nodes)).

An image pull and the stop grace run inside one turn: set the job's `ContainerJob::MAX_TURN` above both. Once a job sets
one, the node's `--max-turn` does not change that type's limit. Keep the log target
`bollard` at `info` or above, as it logs request bodies with secret environment at `debug`. From 0.29.4 the logging of
`App` caps it there, whatever `RUST_LOG` says; an embedded host with its own subscriber puts `cicada_app::log_filter`
on each layer that writes ([containers](guide/containers.md)). A container actor that
ends `runtimeErrors` met `max_errors` runtime errors in a row: check that Docker answers on that node. Send `Remove`
before deleting a container actor; leftovers carry the spec's labels, so `sweep` with a label removes them, and an
[`OrphanWatch`](guide/containers.md#find-containers-without-their-actor) reports containers whose actor is gone.

A node that serves the [transcripts](guide/agents.md#reading-a-transcript) of agent runs on its own Docker holds one
Docker log stream per live viewer, at most 32 per `AgentRuns`. Viewers on other nodes, or past that cap, see events at
the archiver's interval (2 s by default), later while it backs off.

### Agent runs and their doors

From 0.37.0 each [agent run](guide/agents.md#running-a-run) has a bridge network of its own, and each Claude Code run
a [door](guide/agents.md#the-runs-door) container beside its agent; from 0.39.0 so does each `command` run with an
egress profile, whose door is only a proxy.

- **Docker 28** or later on every daemon that runs agent containers (isolated networks); the container runtime alone
  needs 25. On an older Docker a run ends `notStarted` with Docker's message.
- **Address pools.** Each run in progress holds one network, from its create until its `Remove`, the read of `/out`
  included. Docker's default address pools give about 30 (31 /16 and /20 subnets, minus the networks the daemon already
  has), so they bound the runs one daemon has in progress at once; a run past them ends `notStarted` at once with
  Docker's "all predefined address pools have been fully subnetted". Widen them with `default-address-pools` in the
  daemon's `daemon.json`: `{"base": "10.200.0.0/16", "size": 24}` gives 256 networks, as a run needs only a few
  addresses.
- **Left networks.** A network whose removal kept failing is logged as a warning naming it and left: `docker network
  prune --filter label=cicada.agent-run` removes those no container uses.
- **The secret store.** Every node that hosts the run type or the door type gets the same `SecretStore`, such as
  `FolderSecrets` on `/run/secrets`, holding the LLM key (or, with `keyKind = "oauthToken"`, a subscription's token)
  under the catalog's `keySecret`, each MCP server's secret, and the app tool route's secret. A `command` run's door
  reads no key. Without the store or a secret, or with an empty one, a run ends `notStarted` (`door`) naming the
  secret. The door's `/in` holds `door.json` and every key, at most 1 MiB together counted in 4 KiB pages, else the run
  ends `notStarted` (`door`) naming the size.
- **The egress network.** Create the catalog's `egressNetwork` on each Docker host before the first run; a missing one
  fails each door's create until the door ends `failed`. It must route out to the LLM upstream, the hosts of the egress
  profiles and the MCP servers. A host on a private address (a registry in the operator's network, a service on the
  egress network) needs `private = true` on its profile entry, or the door refuses it (`egressPrivate`). The door
  looks names up as absolute names, so a name only in the door's `/etc/hosts` does not resolve: give it in DNS (on
  Docker, a network alias on the egress network resolves).
- **The app's tools.** A door reaches the node of the catalog's `[app]` URL from the egress network, so that URL must
  resolve and connect from there on every node that hosts doors. Where the door and the node are on different machines,
  put the route behind the host's own TLS and name it `https`. Whoever holds the route's secret can call any of the
  app's tools as any run; an unusable secret makes the route answer `503`, logged at most once a minute.
- **The door's wait.** A run's agent waits at most 5 minutes for its door's `GET /ready`, room for the pull
  of the door's image on a new node; pre-pull it to keep the wait short. A door that stopped on its own (exited,
  failed or timed out) ends the run `failed` with the reason `door`, with the door's exit code, failure kind, message
  and log tail: start from that tail (a bad key file, a config the door refused, an upstream it cannot reach). A door
  still starting, or running but unreachable, when the wait ran out ends the run `failed` with `runnerFailed` and "the
  door did not answer GET /ready within 5 minutes", without a door log tail; the door's container
  (`<prefix>door-<id>`) is stopped and removed with the run, so look before it goes, or at the node's log, the image's
  pull and the run's network.
- **Images.** Rebuild the door and agent images together at each release
  ([build an agent image](guide/agents.md#build-an-agent-image)).

### Projections

`cicada get projections` shows each [projection](guide/core.md#projections-lists-for-a-screen) the node declares:

- `STATE`: `building` (its version is not complete; reads serve an older one, or the rows built so far), `complete`,
  or `stopped` (a higher version is complete, so this node writes nothing more: a newer node owns it).
- `BEHIND`: the actors the last scan found behind.
- `FAILING`: the actors whose rows could not be made. `-o json`, or `GET /projections`, lists up to 10 of them with
  their error and next try. Each failure is also a warning in the log; it is tried again after 1 s, doubling to 5 min.

Each node answers for itself: ask the node whose status you want. During a first build with mixed `VERSION`s behind
one address, a paged read can meet `409 projection-version-changed` until one version completes
([whose view](guide/http.md#read-projections-over-http)).

### Remove a projection

A projection the app no longer declares keeps its rows in the store: no node runs it, and nothing removes it. Remove
it once every node runs without it, after the rollout that dropped `App::project`:

```text
cicada delete projection old-findings
projection old-findings removed: 2 versions
```

Every version goes, with its rows and what each version had handled, in one transaction. On PostgreSQL it must end
within the 30-second socket time-out; on SQLite it holds the only writer while it runs. One that times out removes
nothing and answers `503`: run it again. The server refuses with `409 projection-declared` while it declares the
projection itself; a name with no version stored is `404 no-such-projection`.

The store does not record which nodes declare a projection, so only the serving node's declaration is checked. Another
node that still declares it is not stopped: its next scan, within 60 seconds, finds every actor behind and builds the
version again (a rebuild; nothing is lost). A node whose runner had stopped because a newer version completed rebuilds
only after it restarts. A scan of such a node that ran across the removal may still mark its version complete: readers
then get `complete: true` with rows missing until that node's next scan writes them. So remove only after every node
runs without the projection.

### Destructive controls

| Operation | Effect |
| --- | --- |
| Pause | Stop new claims; keep running turn and pending messages |
| Purge | End pending messages except the running one as purged |
| Cancel running turn | Request cancellation at heartbeat; only wins before the handler ends |
| Delete | Remove actor and descendants; purge all their pending/running messages |
| Operator retry | Create a new message/id; may repeat external work |

For a flow, [FlowMsg::Cancel](guide/actors.md#cancelling-a-run) starts cleanup and keeps main progress. Cancelling its pending
Continue or running turn only stalls it; deleting a run runs no cleanup.

Inspect direct children before deleting a tree. Independent actors created with `create` remain.
A deleted handler may continue briefly and perform external calls, but cannot commit, even after recreation.
Large trees delete in one transaction: remove leaves first or raise the management node’s PostgreSQL transaction timeout
if the removal cannot finish. Long removals can also block watchers’ renewals.

### The claim limit

The default limit is 5 lost claims. A claim is counted lost when another claimant replaces it without a commit/release.
Hard kills, lease expiry and uncertain commits can cause it; committed handler retries and confirmed releases do not.
The count never decreases, and includes losses beside the work that actually crashed a node.

Inspect `lostClaims` / the wide listing’s `LOST` column. Keep `max_lost_claims` identical on every node;
`None` disables the protection. Fix the underlying problem before retrying: each operator retry starts a fresh message.
Use the structured `Failed.cause` when available, rather than matching an error-text prefix.

### Node table

Nodes heartbeat every 10 s. Display status is alive below 30 s, suspect below 2 min, dead afterward.
A clean stop removes its row; rows over a day old are cleaned by node heartbeats.
The table feeds displays and sampled [node-down alerts](#node-down-alerts): pins select eligible owners and leases
fence turns; node status gates neither. Started systems, including send-only nodes and App workers on the store,
have rows. Initialize-only systems and workers over HTTP do not.

`cicada get nodes` shows `HOSTNAME`; `-o wide` adds `HOSTED`, `VERSION` and `LABEL`, as does the TUI's wide nodes view.
The host name is the machine's, looked up once when the node is built, or `NodeConfig::hostname` when set. A lookup that
is unavailable, non-UTF-8, blank, NUL-containing or over 200 characters is omitted without preventing startup; an
invalid set value fails the start. `VERSION` is the compiled `cicada` crate's version. Set a label such as your
application and its version with `NodeConfig::label`, `--node-label` or `CICADA_NODE_LABEL`
([settings](guide/app.md#settings)). JSON/YAML use `hostname`, `cicadaVersion` and `label`, omitted when absent;
tables show `-`. Table/TUI metadata cells escape newline, carriage return and tab as `\n`, `\r` and `\t`, and other
control characters as `\u{hex}`; JSON/YAML keep the text.

Details stay fixed while a node runs and each heartbeat replaces all three, including absent values. A dead row
keeps its last details until expiry. Container host names may change on restart. Ids remain random by default:
set `CICADA_NODE_ID` where an id should survive restarts, for example from a StatefulSet pod name, and keep it unique
among live nodes. Nodes sharing an id share one row: the last writer's details win, and either clean stop removes it.
A running 0.18 node can leave stale details during a [rollout](how-to/upgrading.md). Host names and labels are not
unique or authenticated identities; host names may identify machines, and the API's access control covers them.

### Node-down alerts

Host the optional monitor once per store, unpinned, with every host reading that same store.
[The setup](guide/actors.md#node-down-alerts) creates its topic, subscriptions and monitor, then sends `Rearm`.
Watch the monitor for terminal failures or deletion, and inspect `lastProblem` and `lastCheckedAt` separately:
caught read failures succeed as turns, so watches say nothing. A missing topic fails the poll and loses its timer;
repair the topic and subscriptions, then send `Rearm` to recover without clearing alert history.

Each due poll calls `ActorSystem::nodes()`, reading every node row and every running turn, within five seconds;
the next poll is due ten seconds after the check ends. The 1000-row cap bounds monitor state, not that read.
Busy-store reads can time out repeatedly and suppress alerts indefinitely (`lastProblem: timeout`). One invalid
row, a backwards sample time or more than 1000 rows rejects the entire sample: no alerts, unchanged history and
`lastCheckedAt`, with polling continuing. A good sample clears `lastProblem`.

A new monitor alerts for every retained dead row; a resumed monitor alerts for newly observed episodes while
keeping its watermarks. Either can produce a burst after downtime. Each new heartbeat followed by two minutes
of silence can alert again; there is no rate limit. Apply one in the receiver if needed.

Sampling creates no death history. Clean-stop removal or pruning before a read leaves no trace; a heartbeat can
race an alert, making its `lastSeen` stale on arrival. Shared node ids share one row, and HTTP workers have none.
An all-cluster outage has no observer until a store and polling monitor are back. Alerts prove neither physical
failure nor that someone was paged; never use them to move pins, claim work or fence outside effects.

### External leases

Remote turns appear under the executor’s id in running turns, outside local concurrency. The server’s TTL/claim limit
apply; stopping a server does not release them. Pins are matched against the requesting executor's id, never the
server's. Workers own their lifecycle and never close their source.

| Failure | Consequence |
| --- | --- |
| Lost completion response | It may have committed; repeat the same report within budget, never rerun the handler |
| Rejected report | Replace it permanently with the returned failure |
| 413 completion | Report too large; repeated losses can exhaust the claim limit |
| Old deeply nested data | Lease response may be unreadable and fatal; repair data before restarting workers |
| 401/403/404/500, redirect or unknown result | Fatal source error; inspect credentials, server version and protocol |
| Failed renewal | No extension confirmed; work stops at its deadline unless a later renewal succeeds |

Use an HTTP client without redirects or hidden mutation retries. Every selected server must support lease routes.
Set timeouts below the lease budget; App uses a 10 s turn timeout and a 30 s overall request timeout.
A proxy’s timeouts/body limit must accommodate those requests and whole completion reports.
[HTTP workers](guide/http.md#run-a-worker-over-http) describes classifications and required permissions.

### Logs

Install a `tracing` subscriber in embedded hosts. App does this and accepts `RUST_LOG`. In an embedded host's
subscriber, use `cicada_app::log_filter(directives)` as the filter of each layer that writes: it accepts the syntax of
`RUST_LOG` and keeps `bollard` at `info` or above. For a line per turn, add the observer
[`TurnLog`](guide/core.md#observers) (target `cicada::turns`; App does not add it). To put a work id or another
field of the message on every log line of a handler, add an observer that
[sets the turn's span](guide/core.md#observers). Mind the filter: a span below the `RUST_LOG` level is disabled, and
its fields are then on no line.

| Signal | Likely cause / response |
| --- | --- |
| Claiming failed / retention sweep failed | Store unavailable; inspect connectivity and capacity |
| Commit refused or rejected | Inspect error, target and contract/control assumptions |
| Lease lost / claim arrived after deadline | Slow store, process pause or blocked runtime |
| Handler still running, does not yield | Move blocking work to spawn_blocking |
| Runtime task panic | Runtime bug; preserve error/context |
| Schema cannot be used and is not enforced | Fix schema and add representative sample tests |
| Observer panic / omitted header | Observer bug or header limits; tracing can be incomplete |
| Completion abandoned / may have applied | Uncertain remote commit; preserve idempotency |

Committed control effects are logged with actor, effect and target. The store does not retain an audit history of
who paused/purged/deleted an actor. A Stopped notification identifies the deleting actor when deletion came from a turn.

## Store tuning

[Store configuration](reference/stores.md) lists all settings and clock behavior.
For PostgreSQL, monitor `pg_notification_queue_usage()`: a listener holding a transaction open or not reading can fill
the queue. A full queue fails COMMIT with SQLSTATE 54000 (unavailable). Polling still handles work while the listener
reconnects, but change feeds need Resync when listening resumes. Older writers/manual SQL need periodic full reads.

### TLS for PostgreSQL

Set `sslmode=verify-full` and `sslrootcert` for a private CA; do not rely on the default prefer mode for verification.
[The TLS reference](reference/stores.md#tls-for-postgresql) covers modes, environment variables and client certificates.

## Telemetry

Attach [ActorTelemetry](guide/core.md#opentelemetry) and configure the host’s OpenTelemetry SDK/exporters.

| Signal | Meaning |
| --- | --- |
| Rising `cicada.message.lag` | Too little capacity for a type or slower handlers/dependencies |
| `cicada.turn.duration`, outcome failed | Terminal failures; inspect span exception |
| Outcome rescheduled | Sender policies are absorbing failures; inspect the dependency |
| Outcome abandoned | No acknowledged commit: lost lease, interrupted stop or uncertain commit |
| Growing pending count / oldestDue | Queue backlog; read stats for a targeted prefix |

Abandoned spans have no exception event even if the handler failed. Timer spans are new traces linked to the sending
turn; ordinary messages propagate their parent. Mailbox depth requires a store query and is not an exported metric.
