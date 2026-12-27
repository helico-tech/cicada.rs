# Operate Cicada

Use this runbook to size a deployment and diagnose a running system.
For version changes use [the upgrade procedure](how-to/upgrading.md); for exact flags use [CLI help](reference/cli.md).

## Sizing

| Resource | Starting point | Watch for |
| --- | --- | --- |
| Turn concurrency | 16 per node | Lag for busy types; slow dependencies |
| PostgreSQL pool | Leave it unset: `serve` and `worker` take what the node needs, its concurrency + 4 + 1 for each projection, and at least 20; with `--types none` the concurrency does not count. A pool that you set stays as it is, and so does the 20 of a node without `App` | Renewal delays from connection starvation; the start warning “The PostgreSQL pool has N connections, fewer than the M this node needs” |
| PostgreSQL connections | Sum node pools plus up to 2 listener/probe connections per node | Server `max_connections` |
| Lease TTL | 30 s, heartbeat every 10 s | Recovery speed versus tolerance of pauses |
| Maximum turn | 15 min, overridable by type | Timeouts and blocking handlers |
| Request body | 1 MiB; `serve --max-body BYTES` or `CICADA_MAX_BODY` | A 413 for a large completion report; many large JSON requests exhausting memory |

Bound HTTP concurrency as well as bytes: parsing a body into JSON can take roughly 90 times its byte size for a list
of tiny values. Remote completion reports contain **all** effects and state, so size their limit for the whole turn:
raise `--max-body` (`CICADA_MAX_BODY`) on every server the workers use. A host that mounts the API itself sets
`ApiConfig::max_request_body_bytes`.
Use `spawn_blocking` for blocking work; blocked tokio threads also stall heartbeats.

SQLite has one writer and belongs on local disk, on one host. Use PostgreSQL for multiple hosts, version 12 or
later. [Store configuration](reference/stores.md) covers timeouts, WAL and TLS.

## Deploying

### dev is not for production

`myapp dev` is for one developer at one machine ([App](guide/app.md#start-a-node-while-you-develop)). Do not deploy it:

- It checks no tokens. Every program that reaches the node can read, change and delete everything.
- It replaces a changed contract without a higher version. Other nodes on the store then claim no more turns of that
  type, and states that no longer fit fail their turns. `serve` refuses such a start instead.
- Its store is a SQLite file in the folder it runs in, which `dev --reset` deletes.

Use `serve` and `worker`. No flag or variable gives them any of this but `--no-auth`, which only turns the auth off.

### Steps

1. Build a host with the store feature and actor types it needs.
2. Set the same retention and claim limit on every node sharing the store.
3. Protect the HTTP API: `serve` requires auth. The host gives scoped tokens with `App::tokens`, or calls
   `App::host_auth()` for a layer of its own ([App](guide/app.md#authentication)). Give a dashboard a `read` token, and
   each token a name: the log then says [who changed what](guide/app.md#who-changed-what). A worker that should not
   reach every type gets a token [limited to types](guide/app.md#limit-a-worker-token-to-types). Use `--no-auth` only on
   a network you trust, never where others can reach the node: it refuses [web
   pages](guide/app.md#web-pages-and-a-node-without-auth) and lets every program pass. Never deploy
   [`dev`](#dev-is-not-for-production).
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
variable is removed and its lines go to `App::tokens`. The OpenAPI document (`GET /openapi.json`,
[docs/openapi.json](openapi.json)) names the scopes of every route, and the check reads them
there, so a client or a proxy rule can be derived from it. The live document has the routes of flow runs and of
container jobs where the host adds them; the committed one always has them.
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
`worker --server`, which runs its start hook over HTTP.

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

A type has a version ([ADR 0100](adr/0100-a-version-per-type.md)). A node starts with the registered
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
claim nothing more of the type and go on with their other types. They still take creates and sends of it, [checked by
the new contract](how-to/upgrading.md#roll-out-a-changed-type). Workers over HTTP with the old contract lease
nothing, of any of their types, until they restart with the new code. Messages of the type wait while no executor with the registered
contract runs, and an actor pinned to a node waits until that node restarts with the new code. `cicada get types`
shows the registered version.

On PostgreSQL the start that replaces a contract holds up the creation of actors, of every type, until the creations
under way have ended. That normally takes some milliseconds. When one takes longer than a second, for example because its
node froze, the others wait for a second and go on for up to 3 seconds, in turns. Every start with a changed contract
does this while that creation hangs, one start at a time, not only the first; a start that waits longer than the socket
timeout of the store (30 s) fails and can be repeated. Sends to actors that exist and their turns take no part in this.
But when a node has more creations waiting than connections in its pool, its claims and other sends wait for a connection
in that second too. Nodes that start with a contract that another one has registered in the meantime hold up nothing.

The removal of a type holds up creations in the same way, also when it is refused because the type has actors. When the
node that replaces or removes a type freezes or is cut off in the middle, creations and other registrations wait until
PostgreSQL ends its session, 5 seconds after its last statement. Cicada sets `idle_in_transaction_session_timeout` for
that transaction alone, and keeps a shorter value of yours.

- **No way back.** Going back to a lower version after a higher one ran is refused at the start; it needs a backup.
- **A change the new code cannot read**, or a flow whose steps change order or id, still needs a new type name or a
  maintenance window.

`DELETE /types/{name}` refuses while actors exist; [delete them](#pause-resume-or-delete-many-actors) first.
Deleting an actor also removes descendants, purges its mailbox and notifies watchers: plan for those effects before
resetting. A type gaining watch variants, or a new Failed cause, changes watcher contracts too. [Upgrading](how-to/upgrading.md) has the version-specific procedures.

## Upgrading

Follow [Upgrade Cicada](how-to/upgrading.md) for every version crossed.
Store opening applies missing migrations; it refuses a newer schema. Only additive migrations permit already-running
old nodes to continue. Start new nodes first for an additive migration, then stop old ones; do not restart/roll back
old nodes against the migrated schema. A non-additive migration requires stopping all old nodes first.
Upgrade nodes before clients unless the release requires coordinated replacement.

## Releasing

Follow [Release Cicada](how-to/releasing.md). The local gate checks a pinned commit and publishes its immutable tag
and GitHub Release. Pushes and tags start no automatic Actions; Linux CI is available manually.

## On call

Start with `health`, `get nodes`, `get workers`, `get turns`, `get outcomes --status failed --handled false --desc` for
the latest [open failures](#open-failures), `get messages --overdue` for [what waits](#what-waits-for-a-node), and
`stats`, which has a row per type: `DUE` and `OLDEST-DUE` say where work waits, and `OPEN` where failures do.

```text
$ cicada stats
TYPE      ACTORS  PAUSED  RUNNING  PENDING  DUE  OLDEST-DUE  FAILED  OPEN
order     120     1       4        37       9    48s         3       0
order.v1  0       0       0        0        0    -           3       2
*         120     1       4        37       9    48s         6       2
```

The last row is the total. A type that is no longer registered keeps its row while it has failures.
Stats reads every row under the prefix: ask every ten seconds or less often. The ready-made actors' own
timers leave no outcome when they end `done` ([timers without outcomes](#timers-without-outcomes)).

To see one piece of work at once, `cicada get tree ADDR --root` prints the whole tree it belongs to, from
the top actor down, with the given actor marked `◀`; add `-o json` to feed it to a script. The tree is read one actor at
a time, so it is a snapshot over many reads: an actor created during the walk may be missing, and one deleted shows as
`(gone)`.

| Symptom | Check | Action |
| --- | --- | --- |
| Every node unready, HTTP 503 | Store connectivity/pool | Restore the store; nodes retry automatically. One broken new connection to PostgreSQL is no outage: the call tries again by itself |
| Mailbox grows | [What waits](#what-waits-for-a-node), hosted types, paused flag, pin, turn duration, concurrency | `get actors --paused` lists the paused ones and `get types` [the paused types](#pause-a-type). Resume or add eligible capacity; [check the pinned owner](#pinned-actors-that-wait) |
| Process run shows `NeedsReconciliation` | Old host process, restart or another live host sharing the node id | [Check and clean up the outside process](#process-runs-needing-reconciliation), then explicitly replace the run if needed |
| Every message fails as state | Stored shape versus decoder | Restore compatibility/defaults, or [repair the state](#repair-the-state-of-an-actor) of the actors that have it |
| `claim limit: N lost claims` | Node crashes, pauses, blocked handlers, uncertain commits | Fix cause, then retry selected messages |
| Failures under a type | `cicada stats --prefix TYPE/` for the count still visible, and `OPEN` for those that need work; `cicada get outcomes --status failed --handled false --prefix TYPE/` for each one that is [open](#open-failures) | Fix the cause, then retry or redrive the failed messages, and [dismiss](#dismiss-a-failure) the others; the count drops as outcomes expire |
| Failed send at commit | Target exists, or its type has [`create_on_send`](guide/core.md#create-an-actor); child-parent/control conflicts | Repair the target/configuration before retrying |
| Timer chain stopped | Cancelled/purged/exhausted timer | Scheduler: Start; debounce/batcher: Flush; flow: Continue to recover, or `FlowMsg::Cancel` to end the run |
| Heartbeat watch stays alive without an alarm | `armed` timer missing/failed, target type/instance and outcomes | Fix the cause; send `HeartbeatWatchMsg::Rearm` at the original deadline. Retry/redrive copies are ignored; Beat claims new activity. See [heartbeat recovery](guide/actors.md#heartbeat-watch) |
| No node-down alerts | Monitor exists, pending `Poll`, `lastProblem`, `lastCheckedAt`, topic/subscribers and monitor failures | Fix the cause; recreate a missing topic and subscriptions, then send `NodeDownMonitorMsg::Rearm`. See [node-down alerts](#node-down-alerts) |
| Placement alert `silent` or `conflict` | The pool's state: the node's `heardAt`, `instance` and `conflict`; the member's logs and probe | A machine that will not return: `Gone` once it is silent; a conflict: one node id per machine. See [placement pool](guide/actors.md#placement-pool) |
| Many flow runs failed on one bug | `cicada get runs --status failed --prefix TYPE/` | Fix the cause, then [retry them in one call](#retry-or-cancel-many-flow-runs) |
| Flow run says `running` and does nothing | `cicada get runs --stuck`, and `cicada get run TYPE/KEY` for the reason and the steps | Fix the cause, then `cicada retry run TYPE/KEY`; see [find a stuck run](guide/actors.md#find-a-stuck-run-and-move-it-on) |
| Flow run parked for long | Untimed open wait as last journal entry, `armed: null`; target mailbox/state | Have targets send missing replies through their saved routes, or delete the run; Continue only parks it again |
| Flow join has only some replies | Open wait names several requests; `replies` holds a subset | Find the missing targets; a timed join keeps partial results when its timeout decision commits. Replies to closed joins are ignored |
| Flow wait past deadline | Paused run or cancelled/purged/failed deadline Continue | Resume / send public Continue to decide timeout; a reply handled first can still win |
| Flow Cancel/cleanup message failed | Older-host refusal or known rejected commit | Reread status. Upgrade all hosts/workers; resend Cancel to a running run, Continue to resume cleanup. A refused cleanup reply needs its target to resend |
| Flow stuck in cancelling | Failed/purged/exhausted cleanup Continue, or an open cleanup wait | Fix the cause and `cicada retry run TYPE/KEY`, which replays the cleanup. Another Cancel does nothing; a parked cleanup needs its reply. One that waits for a permit or a place, under `{id}:wait`: resume the pool's mailbox when it is paused, or retry the failed `Withdraw`; for a run cancelled before 0.41.0 see [upgrading](how-to/upgrading.md#upgrade-to-0410) |
| Supervisor gave up | Child entry, state, restart limit | Correct the entry/deployment; send Start |
| HTTP worker stops | `stopped()` error; auth, route versions, response format | Fix fatal source/protocol problem before restarting |

For failures beyond outcome retention, host [dead letters](guide/actors.md#dead-letters) and explicitly set a watch.
Watch their mailbox too: notifications can queue up. A notification that fails does not notify another watcher.

### Open failures

A failure is open until somebody retries or [dismisses](#dismiss-a-failure) it. This lists the open ones, the newest
first, with the error, the node that ran the message and its start:

```sh
cicada get outcomes --status failed --handled false --desc -o wide
```

Add filters to find one cause among many. After a database was away for ten minutes, for example:

```sh
cicada get outcomes --status failed --handled false \
  --since 2026-01-07T09:00:00Z --until 2026-01-07T09:10:00Z --error-contains "connection refused"
```

| Flag | Only messages |
| --- | --- |
| `--prefix TYPE/`, `--address ADDR` | of the actors of one type, of one actor |
| `--type TYPE` | of this message type |
| `--node ID` | that this node or worker ran: is it always the same machine? Not for `claim limit` failures |
| `--correlation-id ID` | of one request, also those that ended well when you leave out `--status` |
| `--since`, `--until` | that ended in this time |
| `--handled true` | that were retried or dismissed; `RETRIED-BY` in `-o wide` is the id of the copy |

**A failure with the error `claim limit: N lost claims` names no node.** Its turns were lost, each on the node that ran
it, and the node that wrote the failure only counted them. Look in the logs of all your nodes for one that crashed or
hung at those times.

A retry takes a failure off the list, whatever becomes of the copy. When the copy fails too, the copy is an open failure
of its own. [Retry after an incident](#retry-after-an-incident) sends what this list shows again.

**Some filters have no index**: `--type`, `--error-contains`, `--node`, and `--handled` without `--status failed
--handled false`. The server then looks at 10,000 messages per request. The command asks on until it has `--limit` items,
which can take a while in a long history. Add a time, an actor or `--status failed --handled false`: the open failures
have an index of their own, so this stays fast however much is stored. A client that reads `GET /outcomes` itself must
[read until `next` is null](guide/http.md#list-outcomes).

### What waits for a node

This lists the next message of each actor that is due while nobody runs it, the longest overdue first:

```sh
cicada get messages --overdue --limit 10
```

A message that is seconds late waits for its turn. A list that stays full, or messages that are minutes late, mean too
few nodes, too low a concurrency, a type that no node hosts, or [a paused type](#pause-a-type): `get types` shows which.
Actors that are paused by themselves are not in it. An actor that is
[pinned](#pinned-actors-that-wait) to a node that is away is.

### Timers without outcomes

The ready-made actors' own timers leave no outcome when they end `done`: the placement pool's `Check` and
each member's `Offer`, the scheduler's `Tick`, the node-down monitor's `Poll` and the container actor's `Poll`. A failed
one is listed, and a retried copy keeps the timer's retention. `get message ID` and `get caused ID` answer not
found for a hidden timer, so a trace up from what it caused stops there: from a scheduled `Run`, a pool's `Alert` or
grant `Notify`, a container's progress, end or flow reply, or a `NodeDown`. The caused message itself is listed.
`Run`, a debouncer's or batcher's `Flush`, a heartbeat watch's `Expire` and a flow's `Continue` stay listed: each comes
once per thing that happens, and is what you trace.

A problem inside a timer's turn that ends `done` does not show as a failed timer. It shows in what the turn causes or in
the actor's state: a container runtime error in the container actor's `errors` and its end, a node-down read problem in
the monitor's `lastProblem`, a node marked silent in the pool's state and its `silent` alert.

The store still keeps a minimal record of each hidden timer for its retention period (the dedup window); no command
shows it.

### Pinned actors that wait

Read the actor's `PINNED-TO` / `pinnedTo` and inspect its mailbox:

```sh
actor=reports/host-a
cicada get actor "$actor" -o wide
cicada get mailbox "$actor"
cicada get nodes
cicada get workers
```

The chosen owner must poll that type. A node row can help find it, but a live heartbeat proves neither eligibility nor
polling. Workers over HTTP have no node row, but [`cicada get workers`](#worker-list) shows when each last asked for
work, which tells an owner that is away from one that finds no work; it does not prove eligibility either. Other owners
leave the work pending without new attempts, lost claims, failures or automatic reassignment. Start the owner with its
original id and the needed type. The owner must also hold the type's registered contract: after a newer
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
creates a second one there; the actor cannot tell. The outputs of a container in a `FolderOutputStore` are written by
one process: keep the root on one machine, host or pin on one node the container actors that write it, and run their log
archiver there. A root on a mount shared by several nodes is not supported ([keep outputs in a
folder](guide/containers.md#keep-outputs-in-a-folder)). An `ObjectOutputStore` on an object store that every node
reaches has no such limit ([share outputs between nodes](guide/containers.md#share-outputs-between-nodes)).

An image pull and the stop grace run inside one turn, which may take one hour: the default of `ContainerJob::MAX_TURN`.
The node's `--max-turn` does not change it, unless the job sets `None`. Keep the log target
`bollard` at `info` or above, as it logs request bodies with secret environment at `debug`. The logging of
`App` caps it there, whatever `RUST_LOG` says; an embedded host with its own subscriber puts `cicada::app::log_filter`
on each layer that writes ([containers](guide/containers.md)).

A container actor that ends `runtimeErrors` met `max_errors` runtime errors in a row: check that Docker answers on that
node. The actor logs a warning at the first of them and when it gives up. Or a step was cut off at the turn limit 6
times: the end's `reason` then names the step and the limit, and a pull that needs longer needs a
[higher `MAX_TURN`](guide/containers.md#a-step-that-takes-too-long). Its container stays, and may still run, until you
send `Remove`; the actor [removes most other ended containers](guide/containers.md#removal-at-the-end) itself. Send
`Remove` before deleting an actor whose container is not removed yet; leftovers carry the spec's labels, so `sweep`
with a label removes them, and an [`OrphanWatch`](guide/containers.md#find-containers-without-their-actor) reports
containers whose actor is gone.

A node that serves the [transcripts](guide/agents.md#reading-a-transcript) of agent runs on its own Docker holds one
Docker log stream per live viewer, at most 32 per `AgentRuns`. Viewers on other nodes, or past that cap, see events at
the archiver's interval (2 s by default), later while it backs off.

### Agent runs and their doors

Each [agent run](guide/agents.md#running-a-run) has a bridge network of its own, and each Claude Code run
a [door](guide/agents.md#the-runs-door) container beside its agent; so does each `command` run with an
egress profile, whose door is only a proxy.

- **Docker 28** or later on every daemon that runs agent containers (isolated networks); the container runtime alone
  needs 25. On an older Docker a run ends `notStarted` with Docker's message.
- **Address pools.** Each run in progress holds one network, from its create until its last container is removed at its
  end, after the read of `/out`. Docker's default address pools give about 30 (31 /16 and /20 subnets, minus the
  networks the daemon already has), so they bound the runs one daemon has in progress at once; a run past them ends
  `notStarted` at once with Docker's "all predefined address pools have been fully subnetted". Widen them with
  `default-address-pools` in the daemon's `daemon.json`: `{"base": "10.200.0.0/16", "size": 24}` gives 256 networks, as
  a run needs only a few addresses.
- **Left networks.** A network whose removal kept failing is logged as a warning naming it and left: `docker network
  prune --filter label=cicada.agent-run` removes those no container uses.
- **The secret store.** Every node that hosts the run type or the door type gets the same `SecretStore`, such as
  `FolderSecrets` on `/run/secrets`, holding the LLM key (or, with `keyKind = "oauthToken"`, a subscription's token)
  under the catalog's `keySecret`, each MCP server's secret, and the app tool route's secret. A `command` run's door
  reads no key. Without the store or a secret, or with an empty one, a run ends `notStarted` (`door`) naming the
  secret. The door's `/in` holds `door.json` and every key, at most 1 MiB together counted in 4 KiB pages, else the run
  ends `notStarted` (`door`) naming the size.
- **The egress network.** Create the `egressNetwork` of the catalog's `door` section on each Docker host before the
  first run; a missing one fails each door's create until the door ends `failed`. It must route out to the LLM
  upstream, the hosts of the egress profiles and the MCP servers. A host on a private address (a registry in the
  operator's network, a service on the egress network) needs `private = true` on its profile entry, or the door refuses
  it (`egressPrivate`). The door looks names up as absolute names, so a name only in the door's `/etc/hosts` does not
  resolve: give it in DNS (on Docker, a network alias on the egress network resolves).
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
- **A node that dies while a door starts.** Another node, or the same one when it is back, takes the run over once the
  lease ran out (30 seconds by default). A door that had not got its files yet is
  [made again](guide/containers.md#a-start-without-its-secret-files), and the agent, which waits for it, goes on.
- **Images.** Rebuild the door and agent images together at each release
  ([build an agent image](guide/agents.md#build-an-agent-image)).

#### The disk of agent runs

An agent run can write until the disk that holds Docker's data is full. Its limits cover time, CPU, memory and what is
copied from `/out`; the files it writes in its container have no limit. Docker can enforce one only on some storage
drivers, so Cicada has no setting for it. On a full disk every container of that Docker fails to write and image pulls
fail. A database or a `FolderOutputStore` on the same disk fails too.

- **Give Docker's data a volume of its own** on each node for agent runs, apart from the system, the node's database
  and its outputs. A run that fills it then stops only the containers of that Docker. The folder is `data-root` in the
  daemon's `daemon.json`, `/var/lib/docker` by default. With Docker's containerd image store, images and the files of
  containers are under containerd's `root` instead, `/var/lib/containerd` by default: put that on the volume too.
- **Watch the volume's free space**, and alert well before it is full: one run can fill it within minutes.

  ```sh
  df -h "$(docker info --format '{{.DockerRootDir}}')"   # on the Docker host; also /var/lib/containerd
  docker ps --size --filter label=cicada.container.prefix=agent-   # what each agent container wrote; your own prefix
  docker system df                                       # images, containers and build cache together
  ```

- **When it fills up**, find the container with `docker ps --size`. Its name is a random id, not the run's key; the
  run's address is the label `cicada.agent-run` of the container's network, `<container>-net`:

  ```sh
  docker network inspect --format '{{index .Labels "cicada.agent-run"}}' agent-3f2a…-net
  ```

  [Cancel that run](guide/actors.md#cancelling-a-run). Its files go when its container is removed.
- **Old images** take space too. `docker image prune` removes only dangling images, those without a tag, so an old
  tagged agent image stays. `docker image prune -a` removes every image no container uses at that moment, the agent and
  door images included: a run whose image has the pull policy `never` then cannot start until the image is back. Nor can
  one with `ifMissing` when its image was only built on that host, as no registry has it.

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
it once every node runs without it, after the rollout that dropped `App::project`. `get projections --undeclared` lists
what the server does not declare:

```text
cicada get projections --undeclared
NAME          VERSIONS           CREATED
old-findings  1, 2 (incomplete)  90d, 30d
cicada delete projection old-findings
projection old-findings removed: 2 versions
```

A version that says `(incomplete)` was never built to the end; the one before it was still served.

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

### Pause a type

When a remote service is down, or a handler does damage, hold every actor of its type at once:

```sh
cicada pause type mailer
```

Once the command has answered, no node and no worker starts a turn of a `mailer`, **also not of one that is created
later**. Messages are accepted and wait, and turns that run end as always: wait until `get turns --prefix mailer/` is
empty before you repair something under them. `get types` shows the pause:

```text
$ cicada get types
NAME    VERSION  PAUSED  MESSAGES
mailer  2        true    3
order   1        false   5
```

Repair the cause, and let them go on. The nodes start at once with what waited:

```sh
cicada resume type mailer
```

- **An actor that you paused by itself** with `pause mailer/acme` stays paused until you resume it by itself. `PAUSED`
  in `stats`, `get actors --paused` and the `paused` of an actor tell of that pause alone, not of the pause of its type.
- **What waits still counts as due.** `DUE` and `OLDEST-DUE` in `stats` grow, and `get messages --overdue` lists it, so
  an alarm on them goes off in a long pause.
- **What a ready-made type does for others stops too.** While `cicada.permits` or `cicada.placement` is paused, the flows
  of every type that ask it for a permit or a place wait. While `cicada.container` is paused, its containers run on,
  also past their `timeout`, and nobody collects their end until the resume.
- **A pause can fail with "is paused, but a claim from before the pause has not ended".** The type is paused, but a node
  hangs in a claim, and that turn may still start. Pause again: when it answers without the error, none will. In a
  program, test the type of the problem for `urn:cicada:problem:claim-under-way`, with the status `503`.
- **With hundreds of thousands of due actors of a paused type on PostgreSQL, claims of the other types get slower**,
  as each walks past them: up to about 65 ms a claim with 950,000, in place of 0.1. The nodes still work.
  An actor that is paused by itself does not count here, so when it hurts, [pause those actors
  too](#pause-resume-or-delete-many-actors), and resume them later.
- **A deploy keeps the pause**, also one with a new version of the type. Removing the type ends it.
- **To stop a turn that runs**, use `cancel turn mailer/acme`.
- **Every node must run 0.42.0 or later.** An older one goes on with the type.
- Over HTTP it is `POST /types/mailer/pause` and `/resume`, with an `operator` token.

### Pause, resume or delete many actors

To hold one tenant, name its actors by their label, by the start of their address, or by both. Look first at what the
filter takes:

```sh
cicada get actors --prefix order/ --label tenant=acme
cicada pause actors --prefix order/ --label tenant=acme
```

The pause holds the actors that exist now. Turns that run end as always. Later, let them go on:

```sh
cicada resume actors --prefix order/ --label tenant=acme
```

One call takes at most 1000 actors, and a delete also stops after 5 seconds. It then says that more remain: run it
again. A script reads that from `more`.

**Empty a type, and remove it.** A type cannot be removed while it has actors. Stop what creates them first, and then
delete them by the prefix `TYPE/`, with the slash: `sync` alone is also the start of `sync-log/7`.

```text
$ cicada delete actors --prefix sync/
Delete the first 1000 actors of more with the prefix sync/ on http://localhost:8080, with every descendant and all their messages? [y/N] y
1000 actors deleted; more remain, run it again
```

A yes deletes the actors that the question counted, by their addresses. One that was created since stays, but for two
cases: a new child of a counted actor goes with it, and so does an actor that was created again under a counted address.
`--yes` skips the question. A script needs it, as nobody can answer there:

```sh
while [ "$(cicada delete actors --prefix sync/ --yes -o json | jq .more)" = true ]; do :; done
cicada delete type sync
```

- **A delete has no undo**, and takes every descendant of an actor along, also one of another type or without the
  label. `get tree ADDR` shows them. The question counts the actors that you selected, without such descendants. The
  answer can be lower, as an actor that went with one above it is not counted.
- **An empty value is refused**, over HTTP also a `null`. `--prefix "$TYPE"` without a value in `TYPE` is an error and
  acts on nothing. But `--prefix "$TYPE/$KEY"` without a `KEY` is a whole type.
- **A prefix is text.** `order` also takes `order-archive/7`, and `order/7` also `order/71`. `cicada.` takes the actors
  that Cicada itself runs on, such as schedulers, supervisors and permit pools.
- **A resume by filter also resumes what somebody paused by itself.** `get actors --paused` with the same filter shows
  all that are paused.
- **For every actor of a type** use [`pause type`](#pause-a-type): it is one write, and it also holds actors that are
  created later. A call that changes more than 100 actors makes every projection check all its actors.
- **A delete of a flow run runs no cleanup.** [Cancel the runs](#retry-or-cancel-many-flow-runs) first, and delete them
  once they ended.
- **A delete of a container job leaves its container running**, and then only the
  [orphan watch](guide/containers.md#find-containers-without-their-actor) finds it. First cancel the flow run that
  started it, or send the job `Remove`: `cicada send cicada.container/build-7 --type Remove`. Delete the job once its
  phase is `removed` ([removal at the end](guide/containers.md#removal-at-the-end)).
- **A delete that fails says where it stopped**: `Actors deleted: 312. The delete of sync/eu then failed: …`. Those 312 are
  gone. A repeat stops at the same actor for as long as it fails, for example because its tree is too large for one
  transaction: [delete its leaves first](#destructive-controls).
- **To act on a list**, repeat `--actor order/7`. An actor that does not exist is skipped.
- Over HTTP, with an `operator` token, `addresses` takes the place of the filter for such a list. In Rust these are
  `ActorClient::bulk_pause_actors`, `bulk_resume_actors` and `bulk_delete_actors`, and in TypeScript
  `cicada.bulkPauseActors`, `.bulkResumeActors` and `.bulkDeleteActors`:

```sh
curl -X POST http://localhost:8080/actors/bulk-pause -H 'Content-Type: application/json' \
  -d '{"prefix": "order/", "labels": {"tenant": "acme"}}'
# {"affected":312,"more":false}
```

### Repair the state of an actor

When the state of an actor no longer decodes, each of its messages fails with the cause `state`. First see whether new
code can read the old state, for example with a serde default: that repairs every actor at once. To repair one actor,
replace its state. Its messages, children, parent, labels and pin stay.

1. Pause the actor, and wait until no turn runs on it. `get turn` then says that there is none:

   ```sh
   cicada pause order/1042
   cicada get turn order/1042
   ```

2. Save the actor once, and take its state and its version from that file. Two reads could give you the state of one
   moment and the version of another, and the replace would then undo what was written in between. `order.json` is also
   your copy of the old state: keep it.

   ```sh
   cicada get actor order/1042 -o json > order.json
   jq .state order.json > state.json
   jq .version order.json
   ```

   Use `jq` 1.7 or later (`jq --version`). An older one rounds every integer beyond 2^53, also those you do not touch,
   and the schema accepts the wrong number.

3. Correct `state.json`, and put it back with that version, here 17:

   ```text
   $ cicada replace state order/1042 --file state.json --expected-version 17
   state of actor order/1042 replaced, now version 18
   ```

4. Resume the actor, and send what failed since the incident again:

   ```sh
   cicada resume order/1042
   cicada retry messages --address order/1042 --since 2026-01-07T09:00:00Z
   ```

**The schema does not know what a state means.** The new state must match the state schema of its type, and nothing else
is checked. Know what the code does with each field that you change.

**Leave the journal of a flow alone.** The state of a flow run holds the results of its steps. A changed journal can
match the schema, and still make the run do a step twice, skip one, or fail because it no longer fits the code. For a
run that failed in a step, use [`retry run`](#retry-or-cancel-many-flow-runs) instead. Only when the state of the run
itself no longer decodes does `retry run` not help: then use this recipe, and change no more than what does not decode.

**The actor may be another one by now.** When an actor is deleted and created again, by its supervisor for instance, its
version starts at 0 again and can be the one that you read. The replace then writes your state to the new actor. So stop
the supervisor first, or compare the `createdAt` of the actor with that in `order.json` just before you replace.

- **`409 turn-running`**: a turn runs. Pause the actor and wait, or stop the turn with `cancel turn`.
- **`409 state-version-changed`**: the state was written after you read it, by a turn, by another operator, or by your
  own earlier try whose answer was lost. This call wrote nothing. Read the actor again: if it has your state, you are
  done, and else start from what it has.
- **`413`**: the request is over 1 MiB, the default limit. Start the node with a higher
  [`--max-body`](#sizing).
- **A turn that lost its lease** may still call other systems for a moment, but it cannot commit over your repair.
- **The order changes.** The retried messages run after those that waited.
- Projections and change streams see the new state at once, like one that a turn wrote.
- Over HTTP it is `PUT /actors/order/1042/state`, with an `operator` token. In Rust it is
  `ActorClient::replace_state`, and in TypeScript `cicada.replaceState`:

```sh
curl -X PUT http://localhost:8080/actors/order/1042/state -H 'Content-Type: application/json' \
  -d '{"state": {"lines": []}, "expectedVersion": 17}'
```

### Destructive controls

| Operation | Effect |
| --- | --- |
| Pause | Stop new claims of one actor, of [many](#pause-resume-or-delete-many-actors) or of [a whole type](#pause-a-type); keep running turns and pending messages |
| Purge | End pending messages except the running one as purged |
| [Replace the state](#repair-the-state-of-an-actor) | Write a new state in place of the stored one; keep the messages and children |
| Cancel running turn | Request cancellation at heartbeat; only wins before the handler ends |
| Delete | Remove an actor, or [many](#pause-resume-or-delete-many-actors), and their descendants; purge all their pending/running messages |
| Operator retry | Create a new message/id; may repeat external work |
| Dismiss | Take a failure off the open ones for good; the message can still be retried by its id |

For a flow, [FlowMsg::Cancel](guide/actors.md#cancelling-a-run) starts cleanup and keeps main progress. Cancelling its pending
Continue or running turn only stalls it; deleting a run runs no cleanup.

Inspect direct children before deleting a tree. Independent actors created with `create` remain.
A deleted handler may continue briefly and perform external calls, but cannot commit, even after recreation.
Large trees delete in one transaction: remove leaves first or raise the management node’s PostgreSQL transaction timeout
if the removal cannot finish. Long removals can also block watchers’ renewals.

### Retry after an incident

List the failures first, and then retry with the same filters. The list shows exactly what goes:

```sh
cicada get outcomes --status failed --handled false \
  --prefix order/ --until 2026-01-07T09:10:00Z --error-contains "connection refused"
cicada retry messages \
  --prefix order/ --until 2026-01-07T09:10:00Z --error-contains "connection refused"
```

The filters are `--address`, `--prefix`, `--type`, `--error-contains`, `--since` and `--until`; `--prefix ""` is every
open failure. **Give `--until` the time of your list**, or a message that fails in between goes too. One call sends at
most 1000 messages, and stops after 5 seconds: run it again while it says that more remain. Without `--until` that may
never end while the cause is not fixed, as the copies that fail again match too. Over HTTP it is
`POST /messages/bulk-retry`:

```sh
curl -X POST http://localhost:8080/messages/bulk-retry -H 'Content-Type: application/json' \
  -d '{"prefix": "order/", "until": "2026-01-07T09:10:00Z", "errorContains": "connection refused"}'
```

A filter skips a message that was **already retried**: one for which a copy was accepted, by an earlier bulk retry, by
`retry message ID` or by a redrive of the [dead letters](guide/actors.md#dead-letters). The store records that on the
failed outcome when it accepts the copy, and keeps it as long as the outcome. What happens to the copy does not matter:
it may be waiting, done, or gone because its retention removed it. So you can call it again, or from two places at once,
and no message is sent twice. A filter also skips what was [dismissed](#dismiss-a-failure).

- The copy is the message as it was: the same actor, type, payload, sender, correlation id, headers, retry policy and
  retention. Its id is new, and its `causedBy` is the id of the failed message. An actor that looks at the sender takes
  it, so a flow that waits for a `Reply` goes on. A message that came over HTTP has no sender, and its copy has none.
- A copy can be outdated. When a child flow failed and its `Reply` failed at the parent too, send the `Reply` again
  first and then [retry the parent](guide/actors.md#retry-a-run-whose-child-failed), not the child. If the child was
  retried first, the old `Reply` fails the parent, even when the child ends well. `retry run` on the parent repairs
  that.
- A redrive marks the failed message only while its outcome is kept, 7 days by default. After that there is nothing left
  that a bulk retry could send.
- A copy that fails again is a new failed message. The next call retries the copy, once.
- A retry by id (`retry message ID`, or `--id`) does not look at the marks. Each call sends another copy.
- Cancelled messages are not matched by a filter. Retry them by id.
- A retry to an actor that is gone is refused, unless its type has [`create_on_send`](guide/core.md#create-an-actor):
  then the retry creates the actor, with its first state.

### Retry or cancel many flow runs

A [flow](guide/actors.md#flows) run that failed leaves no failed message, so `retry messages` does not reach it. Deploy
the fix, look at the runs that failed since the incident began, and retry them with the same filter:

```sh
cicada get runs --status failed --prefix flows.onboarding/ \
  --ended-since 2026-01-07T09:00:00Z --ended-until 2026-01-07T11:30:00Z
cicada retry runs --prefix flows.onboarding/ \
  --ended-since 2026-01-07T09:00:00Z --ended-until 2026-01-07T11:30:00Z
```

```text
200 runs retried
```

Each run goes on from where it failed. The filters are `--prefix`, `--label`, `--ended-since` and `--ended-until`;
`--prefix ""` is every flow. Name single runs with `--run TYPE/KEY`, once for each. One call takes at most 1000 runs.
After 5 seconds it stops at the next run that it could ask; runs that it skips do not stop it, so a call that finds few
can take longer. Run it again while it says that more remain.

**Give `--ended-until` the time of your list.** A run that fails again is a failed run again. With this time the next
call leaves it out, gets to the older runs, and comes to an end. Without it that may never end while the cause is not
mended: the newest 1000 runs are retried each time, and the older ones never.

Over HTTP it is `POST /flows/bulk-retry`, with an `operator` token:

```sh
curl -X POST http://localhost:8080/flows/bulk-retry -H 'Content-Type: application/json' \
  -d '{"prefix": "flows.onboarding/", "endedSince": "2026-01-07T09:00:00Z", "endedUntil": "2026-01-07T11:30:00Z"}'
```

- **[Stuck runs](guide/actors.md#find-a-stuck-run-and-move-it-on)** are not failed runs. `get runs --stuck` lists them,
  and `retry runs --prefix flows.onboarding/ --stuck` moves them on. This takes no `--ended-until`, as they have not
  ended. So mend the cause first: runs that get stuck again match again, and repeating the command may never end.
- **To stop runs**, use `cicada cancel runs` with `--prefix`, `--label`, `--stuck` or `--run`. It takes the runs that
  `get runs --status running` lists. Each cleans up and is then cancelled. That has no undo.
- **When a cancel failed**, such as on a saved input that the code no longer reads, the run stays as it was. A filter
  then skips it, so that repeating the command comes to an end.
  `get outcomes --status failed --prefix flows.onboarding/` shows the failure. Deploy the fix, then send the message
  again with `retry messages --prefix flows.onboarding/ --type Cancel`. `cancel runs --run TYPE/KEY` always asks the run
  again, also when somebody dismissed the failure. A filter asks it again too once the run has taken another turn.
- **You can call it again**, also from two places at once: a run that was asked already is not asked twice. When that
  message failed before `--ended-until`, or somebody cancelled or purged it, the next call sends another.
- **Runs that cannot be retried are skipped**, and are not in the count: a run that is done, or one that failed in the
  cleanup after a cancel. `cicada get run TYPE/KEY -o json` says why in `notRetryable`.
- **A parent whose child failed** retries that child by itself
  ([retry a run whose child failed](guide/actors.md#retry-a-run-whose-child-failed)).
- **A filter needs [the list of runs](guide/actors.md#list-the-runs)**. While the node still builds it, a line on
  standard error says that runs may be missing: run the command again later. `--run` works without the list.

### Dismiss a failure

Some failures need no retry: the order was cancelled, or you did the work by hand. Dismiss them, and they leave the
[open failures](#open-failures). A bulk retry with a filter then skips them:

```sh
cicada dismiss message 0b9c0d1e
cicada dismiss messages --type SendMail --until 2026-01-07T09:10:00Z --error-contains "no such mailbox"
```

`dismiss messages` takes the filters of `retry messages`, so `get outcomes --status failed --handled false` with them
shows what goes. Over HTTP it is `POST /messages/bulk-dismiss`, with the body of a bulk retry; one message is one id in
`ids`. It answers how many it dismissed: `affected` leaves out what is unknown, did not fail or was dismissed before.

- **Nothing is deleted.** The outcome stays until its retention ends, and `get outcomes --handled true` still shows it.
  So a client that sends the id again still gets its duplicate, and nothing runs twice.
- **There is no undo.** A dismissed message can still be sent again by its id: `retry message ID`.
- In `cicada stats` it leaves `OPEN` and stays in `FAILED`, which counts every failure that is kept.
- A flow run whose failed message you dismissed is still [stuck](guide/actors.md#find-a-stuck-run-and-move-it-on), and
  `retry run ADDR` still moves it on.
- A letter in the [dead letters](guide/actors.md#dead-letters) stays: `Discard` forgets it.

### The claim limit

The default limit is 5 lost claims. A claim is counted lost when another claimant replaces it without a commit/release,
or when its lease ran out and an operator [replaces the state](#repair-the-state-of-an-actor) of the actor.
Hard kills, lease expiry and uncertain commits can cause it; committed handler retries and confirmed releases do not.
The count never decreases, and includes losses beside the work that actually crashed a node.

Inspect `lostClaims` / the wide listing’s `LOST` column. Keep `max_lost_claims` identical on every node
(`cicada get nodes -o wide` shows each one's as `MAX-LOST-CLAIMS`);
`None` disables the protection. Fix the underlying problem before retrying: each operator retry starts a fresh message.
Use the structured `Failed.cause` when available, rather than matching an error-text prefix.

### Node table

Nodes heartbeat every 10 s. Display status is alive below 30 s, suspect below 2 min, dead afterward.
A clean stop removes its row; rows over a day old are cleaned by node heartbeats.
The table feeds displays and sampled [node-down alerts](#node-down-alerts): pins select eligible owners and leases
fence turns; node status gates neither. Started systems, including send-only nodes and App workers on the store,
have rows. Initialize-only systems and workers over HTTP do not: the [worker list](#worker-list) is not a liveness
signal for alerts.

`cicada get nodes` shows `HOSTNAME`; `-o wide` adds `HOSTED`, `VERSION`, `LABEL`, `CONCURRENCY` and `MAX-LOST-CLAIMS`,
as does the TUI's wide nodes view. Compare `TURNS` with `CONCURRENCY` to see how full a node is.
`cicada get node ID` prints below its row every setting the node runs with:

```text
SETTING              VALUE
store                postgres
concurrency          16
leaseTtl             PT30S
heartbeatInterval    PT10S
defaultMaxTurn       PT15M
maxLostClaims        5
outcomeRetention     PT168H
shutdownGracePeriod  PT30S
```

`maxLostClaims` is `off` without a limit. JSON/YAML have the same as `settings`, with null for no limit. A node of an
older version writes no settings: the columns show `-` and the table is left out.

The host name is the machine's, looked up once when the node is built, or `NodeConfig::hostname` when set. A lookup that
is unavailable, non-UTF-8, blank, NUL-containing or over 200 characters is omitted without preventing startup; an
invalid set value fails the start. `VERSION` is the compiled `cicada` crate's version. Set a label such as your
application and its version with `NodeConfig::label`, `--node-label` or `CICADA_NODE_LABEL`
([settings](guide/app.md#settings)). JSON/YAML use `hostname`, `cicadaVersion` and `label`, omitted when absent;
tables show `-`. Tables and the TUI's listings [escape control characters](guide/app.md#command-line-and-terminal-ui);
JSON/YAML keep the text.

Details and settings stay fixed while a node runs and each heartbeat replaces them all, including absent values. A dead row
keeps its last details until expiry. Container host names may change on restart. Ids remain random by default:
set `CICADA_NODE_ID` where an id should survive restarts, for example from a StatefulSet pod name, and keep it unique
among live nodes. Nodes sharing an id share one row: the last writer's details win, and either clean stop removes it.
Host names and labels are not unique or authenticated identities; host names may identify machines, and the API's access
control covers them.

### Worker list

`cicada get workers` lists the workers over HTTP, in Rust and in TypeScript, also those that find no work:

```text
ID      LABEL  HOSTNAME  STATUS  TURNS  LAST-SEEN  FIRST-SEEN  TYPES
busy-1  scans  vm-1      alive   1      4s         2h          reports
idle-1  -      vm-2      dead    0      5m         3h          counter,registry
```

`-o wide` adds `RUNTIME`, `VERSION` (of Cicada), `APP-VERSION` and `CONCURRENCY`. Each is what the worker
[says about itself](guide/http.md#say-what-the-worker-is), or `-` when it says nothing. Compare `TURNS` with
`CONCURRENCY` to see whether a worker is full.

`cicada get worker ID` shows one worker and, below it, its running turns with their start. With `-o json` or `-o yaml` they are in
`turns`. The terminal UI has the same as `:workers` and `:worker ID`.

- A worker is `alive` for 30 s after its last request for work and while it runs a turn, then `suspect`, and `dead`
  after 2 min. The times may lag by 10 s.
- A worker that was killed during a turn stays `alive` until its lease ends.
- A stopped worker stays in the list for a day. A worker with a random id gets a new row at each start.
- A worker on the store (`worker --store`) is a node: look for it in `cicada get nodes`.

[The HTTP guide](guide/http.md#run-a-worker-over-http) describes the route behind it.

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

A row alerts once it was dead at two good samples in a row. The first good sample, and one that comes two minutes or
more after the last, alerts for nothing, so a store outage does not report the nodes that heartbeat again before the
next sample. From that sample on, a new monitor alerts for every retained dead row, and a resumed monitor for newly
observed episodes while keeping its watermarks. Either can produce a burst after downtime. Each new heartbeat followed
by two minutes of silence can alert again; there is no rate limit. Apply one in the receiver if needed.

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
| 413 completion | Report too large; repeated losses can exhaust the claim limit. Raise `--max-body` on the servers |
| Old deeply nested data | Lease response may be unreadable and fatal; repair data before restarting workers |
| 401/403/404/500, redirect or unknown result | Fatal source error; inspect credentials, server version and protocol. A 403 from a node with `--no-auth` can also mean that `--allowed-hosts` lacks the [name you call it by](guide/app.md#web-pages-and-a-node-without-auth) |
| Failed renewal | No extension confirmed; work stops at its deadline unless a later renewal succeeds |

Use an HTTP client without redirects or hidden mutation retries. Every selected server must support lease routes.
Set timeouts below the lease budget; App uses a 10 s turn timeout and a 30 s overall request timeout.
A proxy’s timeouts/body limit must accommodate those requests and whole completion reports.
[HTTP workers](guide/http.md#run-a-worker-over-http) describes classifications and required permissions.

### Logs

Install a `tracing` subscriber in embedded hosts. App does this and accepts `RUST_LOG`. In an embedded host's
subscriber, use `cicada::app::log_filter(directives)` as the filter of each layer that writes: it accepts the syntax of
`RUST_LOG` and keeps `bollard` at `info` or above.

App logs each failed turn on one line under the target `cicada::turns`: the actor, the message type (`msg`), the message
id (`id`), the reason, and whether the message is tried again. A turn that ends well is a `debug` line, so a busy node
stays quiet; `RUST_LOG=info,cicada::turns=debug` shows them all. Turn the log off with `--turn-log off`,
`CICADA_TURN_LOG=off` or `App::quiet_turns()` ([the turn log](guide/app.md#the-turn-log)). An embedded host adds the
observer [`TurnLog`](guide/core.md#observers) itself. To put a work id or another
field of the message on every log line of a handler, add an observer that
[sets the turn's span](guide/core.md#observers). Mind the filter: a span below the `RUST_LOG` level is disabled, and
its fields are then on no line.

| Signal | Likely cause / response |
| --- | --- |
| Turn failed, not retried | The handler gave a final error, or the stored state or the message does not fit the type; the line has the reason. Fix the cause, then [retry the message](#retry-after-an-incident) |
| The runtime (the output store, the read of the log, …) failed; the container's actor tries again | Docker or the output store does not answer on that node. Logged at the first error in a row; another warning follows when the actor gives up after `max_errors` |
| Claiming failed / retention sweep failed | Store unavailable; inspect connectivity and capacity. What a sweep did before it failed stays done, and the next one goes on |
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
| Outcome rescheduled | Retry policies, of a type or a sender, are absorbing failures; inspect the dependency |
| Outcome abandoned | No acknowledged commit: lost lease, interrupted stop or uncertain commit |
| Growing pending count / oldestDue | Queue backlog; read stats for a targeted prefix |

Abandoned spans have no exception event even if the handler failed. Timer spans are new traces linked to the sending
turn; ordinary messages propagate their parent. Mailbox depth requires a store query and is not an exported metric.
