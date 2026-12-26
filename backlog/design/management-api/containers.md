# Containers and agent runs

Twelve operations: eight for containers, in `cicada-containers` behind a new feature `http`, and four for agent runs, in
`cicada-agents`. One of them, the transcript, exists as a route and comes into the document. Nothing in them needs a
migration of the SQL store. The largest part of the work is not a route: it is the stock server's output store, and
reading a log in the same order from two places.

Paths below are relative to `crates/`. The numbers are lines as of `8dc21d27`.

## Which node can serve a live log

A log is live only on a node whose own `ContainerRuntime` talks to the Docker daemon that has the container.
`follow_logs` and `logs_since` (`cicada-containers/src/runtime.rs:201`, `:159`) go to that daemon and nowhere else.

| The actor | Its container is on | A live log comes from |
| --- | --- | --- |
| pinned to node A | A's daemon | A, and any other node whose runtime is the same daemon |
| not pinned | the daemon of whichever node ran the turn | every node that hosts the type, by the documented rule that they all reach one daemon (`actor/mod.rs:700`); if a host breaks that rule, only by luck |
| pinned to, or claimed by, a worker over HTTP | the worker's daemon | no one, unless a serving node shares that daemon: a worker serves no HTTP |

Three things follow.

- **A node cannot send the caller on.** `NodeView` has a host name and no URL. No node can proxy to another or redirect
  to it. The answer names the pin (`pinnedTo`), and a person or a script picks the right server.
- **The other nodes read the output store.** They see a running log there only when both are true: a `LogArchiver` runs
  next to the daemon, and the store is shared. `ObjectOutputStore` is shared; `FolderOutputStore` belongs to one process.
  They are then about 4 seconds behind: 2 for the archiver, 2 for the reader.
- **Without an archiver the store has nothing until the container ends.** The actor copies the log in its `collecting`
  phase (`actor/mod.rs:1640` onward). Until then another node answers the source `none`.

The transcript decides by the pin alone (`cicada-agents/src/transcript.rs:397`): pinned nowhere, or here, means local.
That is wrong in two cases: a second node on the same daemon reads late for no reason, and an unpinned run on a node
without that daemon fails. The new routes ask the runtime instead: `has_label(name, cicada.container.prefix=<prefix>)`
(`runtime.rs:122`). `Some(true)` is live. `None`, `Some(false)` or an error means the store. The label also keeps a
route from showing the log of a stranger's container that has the same name. The transcript should use the same test.

## Shared parts

**Setting it up.** `ContainerRoutes::new(runtime).outputs(store).job::<J>(&settings)` gives a router for
`App::routes` (`cicada-app/src/lib.rs:275`). The host names each job type, as the route needs its prefix and its store.
`AgentRuns` already has all of this (`cicada-agents/src/run.rs`), so its two container types are added by one call. The
routes take `type` as a path parameter and look it up in that map. Handlers copy `cicada-actors/src/flow/routes.rs`.
Each route states its scope next to its description (see node.md), and each crate has a generated document that the node
merges.

**Jobs of any host.** The two projections find their types by contract, with `takes` of flows.md, not from a fixed list. A Rust
worker over HTTP can host container jobs that the serving node does not know, and that is the documented way to get mounts
and secrets. For a type outside the map the routes use the `name` in the state and the router's default runtime and store.
Only a type whose contract is no container job is a 404.

**The container's name and times.** `ContainerState` has no container name, no start and no end time
(`cicada-containers/src/actor/wire.rs:395`). Add optional `name`, `startedAt` and `endedAt`. `CONTAINER_VERSION` goes from
1 to 2 (`actor/mod.rs:90`); that is a contract change without SQL. Old actors read as null, and their name is computed as
prefix + key. The saved name also survives a changed prefix. Note one case: an end that says the name was taken by
another job (`name_taken`, `actor/mod.rs:80`) must read neither log nor files under that name.

**A position.** It is one opaque string, `<line>.<second>:<skip>`. The first half is the number that the next line has in the
store; each live line that was sent raises it by one, for agent containers only a line that the store keeps (`is_stored`). The
second half is the runtime's `LogCursor` (`logs.rs`). On the container's node a read goes on from the cursor. Anywhere
else, and after the container is gone, it starts at the line number and **drops nothing**: `skip` counts lines of that
second from before the number too, so dropping by it would lose lines. A live `tail` without a store does not know the
number; the first half is then empty, and a read from the store looks from line 0 for the second and count.

## GET /containers

**For:** seeing every container job, of all types, with what failed and how long it took.

**How:** a new projection `cicada.container-jobs`, built as `FlowRuns` is (`cicada-actors/src/flow_runs.rs`): one row per
job, ordered by creation, with the declared filters `type` and `status`. `status` joins phase, outcome and exit code into
one word, as a person asks "which failed", not "which exited with another code than 0". The projection tables exist on
SQLite and PostgreSQL (`store/*/schema.rs`), so there is no migration. `prefix` needs one addition to `RowsQuery`
(`cicada-core/src/projection/read.rs:171`): a range on `projection_rows.source`, beside the order index. `/flows` needs
the same. A prefix that is just a type can use the filter `type` today.

**Cost:** one read of a page. SQLite has no index on the filters, so a rare status in a long list reads many rows.
PostgreSQL has a GIN index. The real cost is on writes: a running container's actor commits a turn at each 2-second poll,
and `replace_rows` writes the row and sends a hint also when nothing changed (`projection/runner.rs:200-231`). With 100
running containers that is 50 row writes and 50 hints per second that say nothing. Compare the new rows with the old
ones in `replace_rows`, and when they are equal write only the actor's version and send no hint. Do this first.

**Failures:** 404 when no one declares the projection, 409 for a cursor of an older version.

## GET /containers/{type}/{key}

**For:** one job: status, end, what was stored, and whether this node reads the log live.

**How:** `get_actor`, the state read as JSON, one `has_label` and one `log_end`. The request is left out: it holds the
environment, and so tokens. `GET /actors/{type}/{key}` has it.

**Cost:** one store read, one Docker call of a few milliseconds, one read of the output store. A runtime that does not
answer within 2 seconds counts as not here; the route still answers.

## GET /containers/{type}/{key}/log

**For:** a script that wants the last lines, or the whole log in pages. This one closes the biggest gap, ready-made-1.

**How:** first the store, by `read_logs`; then, on the container's node, `logs_since` from the stored cursor. If neither
has anything and the job has ended, the tail kept in its end, with the source `tail`. So the route always answers
something after the end, also without a store.

**Hard part: `tail`.** When the container is not here, start at `lines - n` of the store. When it is, never use the store: it holds
the first lines only and stops at its cap, so its end is not the end of the log. When the stored log is cut and the job has
ended, answer the tail kept in its end. A running container is not easy. `logs(name, n)` (`runtime.rs:132`) gives plain text: no time, no stream, no cursor. It needs a new
defaulted runtime method, `logs_tail`, that uses Docker's own `tail` with timestamps. Its cursor needs the number of lines
in the last second; when every line of the tail falls in one second, one more read of that second counts them. Another
runtime gets a default that reads from the start, up to the 100,000-line cap.

**Cost:** each live page makes Docker read from the cursor's second. `FolderOutputStore::read_logs` reads its file from
the start each time, so paging through a full log costs the square of its length: 100 pages of 1000 lines read
the 64 MiB file 100 times, half of it on average. Keep byte offsets per 1000 lines in memory, or beside the file.

**Failures:** a log cut at its cap (100,000 lines or 64 MiB) whose container is gone: `cut` is true, and the last lines
are only in `end.logs`. Docker's log rotation can drop lines under a cursor; nothing can detect that. The log driver
`none` gives no lines.

## GET /containers/{type}/{key}/log/stream

**For:** watching a job, the thing people do most.

**How:** the loop of the transcript (`cicada-agents/src/transcript.rs`) moves to `cicada-containers`, as the crate above
may use the one below: stored lines first, then `follow_logs` from the stored cursor, so that no line falls between. A
follow ends by itself when the container ends. The route then waits for the actor's end, reads what the store has more,
and sends `end`. The first event, `source`, tells a reader that sees nothing why: wrong node.

**Cost:** each live reader holds one Docker connection. As for transcripts, 32 at a time are live
(`MAX_FOLLOWS`); later ones on the container's node poll `logs_since` every 2 seconds, with or without a store. A node without
the container reads the store every 2 seconds. No SQL work
but a look at the actor every few seconds.

**Failures:** a daemon restart cuts the follow; the stream opens it again from its position. At a node's stop an open
stream behaves as `/changes` does today: it must not hold the stop back, which needs a test.

## GET /containers/{type}/{key}/files

**For:** seeing what a job left: outputs, an agent's artifacts, its patch, its session.

**How:** `OutputStore::files` (`outputs/mod.rs:55-84`): path, size and mode. The store has no time and no content type.
The files are stored at the end, so `complete` is false before it. `stored` comes from the job's end, not from this node's
settings: a worker may have kept them elsewhere. Without a store the answer is an empty list, not an error.

**After the job is gone.** `Containers::run` deletes its actor at once, and a flow's container goes with its run, while the store keeps
the log. So for a type of the map the log and files routes compute prefix + key and serve what the store has. They answer 404
only when it has nothing.

**Cost:** one read of the store's list; at most 1000 files by default.

## GET /containers/{type}/{key}/files/content

**For:** downloading one file.

**How:** the path is a query parameter, as a path inside a path is encoded wrongly by half of all clients. It goes
through `clean_output_path` (`outputs/mod.rs:236`): absolute, no `..`, no control character. It is never a path on the
host: the folder store looks it up in `files.json` and opens a blob by its hash. `read_file` gives the whole file in
memory, and one file can be as large as the job's output limit, 64 MiB by default. Add a defaulted method `open_file`
that gives size and a stream: the folder store opens the blob, the object store skips its header line and passes the
rest on. A host's own store works unchanged, in memory.

**Safety:** the contents come from a container, so nothing may run in a browser on the node's address. Always
`attachment` and `nosniff`; a short list of text and image types by file extension; HTML, SVG and scripts are
`application/octet-stream`. The container chooses the file name, so `Content-Disposition` gets an ASCII `filename` with `_` for
quotes, backslashes and the rest, and `filename*=UTF-8''…` (RFC 6266). Test with `/out/a";x=.txt` and `/out/résumé.pdf`.

**Failures:** 404 for a file or a job that is not there. An error after the first byte can only cut the body;
`Content-Length` shows it.

## GET /container-orphans and DELETE /container-orphans/{name}

**For:** containers that nobody owns any more, which cost memory and money. Today they are a line in the log of a host
that starts `OrphanWatch`, and neither `App` nor the stock server does (`orphans/mod.rs`).

**How:** `list` by each declared prefix label, then `get_actor` for each key. The order matters: an actor is saved before
its container is made, so a container that is listed first and has no actor is an orphan at once. The removal looks
again, then calls `remove`. It answers 409 when an actor exists.

**Limits, to be said in the guide:** the list is of the answering node's daemon only; ask one node per host. And two
stores that use one prefix on one daemon see each other's live containers as orphans. The delete then kills another
team's job. That is why it takes one name, never a filter, and needs `operator`.

**Cost:** Docker inspects every labelled container for the list (`docker/mod.rs`, `list`), some milliseconds each.

## GET /agent-runs

**For:** the overview of agents: who started what, how it ended, what it cost. `GET /flows` cannot say it: a refused run
and a failed agent are both `done` there.

**How:** a projection `cicada.agent-runs` in `cicada-agents`, from the flow's state: input (author, harness, image, start
of the prompt) and output (`RunEnd`). Filters: `type`, `status`, `outcome`, `author`. No migration. A run's flow commits a
turn only when a step ends, so this list is cheap to keep. The cost of a run that still runs is not in it: that would be a
Docker read for each row.

## GET /agent-runs/{type}/{key}

**For:** one run, with its cost while it runs (ready-made-10).

**How:** the journal of the flow gives the stage and the random id of the two containers (step `setup`). The step names
(`permit`, `place`, `door`, `start`, `end`) are the crate's own, so the route reads them where they are made. `usage`
comes from the run's end. While it runs, the door rewrites `/out/usage.json` whole at each change
(`cicada-sandbox/src/door/server.rs:337`), so `copy_out(<door name>, "/out/usage.json")`, at most 1 file and 1 MiB
(`runtime.rs:247`), reads it from the running container. It needs no change of the door.

**Limits:** only a node on the door's daemon can do this; elsewhere `usage` is null until the end. It is one Docker call
per read, with a limit of 2 seconds. Do not poll it faster than every few seconds.

**The artifacts and the patch have no route of their own.** `container` is an address, and the files routes serve them:
`/out/changes/changes.patch`, `/out/artifacts/…`, `/out/session/<id>.jsonl`.

## GET /agent-runs/{type}/{key}/transcript

**For:** following an agent. The route exists (`cicada-agents/src/route.rs`) and stays as it is. It changes in three
ways: it is mounted with the other agent routes, it is described through `aide` with the type as a path parameter, and
an unknown run answers `no-such-instance` as everywhere else. The TypeScript client then gets a method on it.

## GET /agent-types

**For:** a start form or a CLI that must know which images, tools and models it may name.

**How:** the policy is `Arc<dyn RunPolicy>` with only `check`, so it needs a new method, `describe`, that answers none by
default. `Catalog` answers from its config (`catalog.rs:65`). It gives names, marks, limits, prices and hosts of egress
profiles. It never gives an image reference, a source folder, a URL or a secret's name. A host with a policy of its own
gets `catalog: null` until it writes the method.

**Cost:** none; it is in memory. It is the answering node's catalog: during a deploy two nodes can differ.

## Starting an agent run

A flow start is enough: `PUT /flows/{type}/{key}` with `{"input": {"spec": …, "author": {"id": …, "groups": […]}}}`. The
input is checked against the registered contract, and the policy is checked inside the run. A refused spec ends the run
in a moment with the outcome `refused` and its rule; no container is made and nothing is spent. Cancel is
`POST /flows/{type}/{key}/cancel`.

One thing must be clear in the guide. The holder of the token names the author and the groups, and the node believes it.
A `worker` token is therefore as strong as the strongest group of the catalog. A web app that lets people start runs
must fill in the author on its server.

## What the stock server needs

`cicada-server` gives its container job no output store and runs no archiver (`cicada-server/src/main.rs`,
`ContainerActor::generic(DockerRuntime::new(), …)`). When the container is removed, all but 200 lines are gone. Without
this part the log routes work on it only while a container runs.

0. **A new container starts with an empty store.** The store is keyed by prefix + key, and nothing clears it when a job is made
   again under an old key. With a store on by default the new job would show the old log and files, and a cut log would never
   be replaced. So `create()` calls `store.remove(name)` when `inspect` says `Missing`, not for an adopted container. An agent run
   writes `/cicada/run.json` under that key before its container exists and has random keys, so `AgentContainer` turns this
   off. Test: delete the job, make it again under its key, and see only new lines and files. This comes first.
1. **`CICADA_OUTPUTS`**: a folder, `s3://bucket/prefix`, or `none`. The image sets `/data/outputs`, on the volume it
   already has. Outside the image it is `none` unless set, and the start says so in the log.
2. **`CICADA_OUTPUTS_KEEP_DAYS`**, 30 by default: a task that calls `expire()` each hour. Not `output_retention`: that
   keeps the actors alive that `Containers::run` deletes after their end (`calls.rs`).
3. **A `LogArchiver` task**, so that a running log is in the store too. Only in the process that has the Docker daemon.
4. **The projection** `cicada.container-jobs` and the routes, both on by default.
5. **`outputs` on the request `Run`** (`run.rs`): an optional folder to keep. Today a request cannot ask for files, so
   the files routes would always be empty on this server. It changes the contract of `cicada.container` and amends ADR
   0116.

A folder is for one node only: two processes that write one root break it. Two containers of the image have a volume
each, so nothing breaks there, but each log is then on one node alone and the other says `none`. The server cannot see
the other nodes' settings, so it warns at the start when it has a folder and the store is PostgreSQL. For `s3://`
it calls `check_create_only()` at the start (`outputs/objects.rs:260`), as some S3 look-alikes ignore the condition that
the store relies on. Read the URL with
`object_store::parse_url_opts(&url, std::env::vars())`: `parse_url` alone ignores the `AWS_*` variables, also the endpoint that MinIO
needs. The server's help names them. The feature `objects-aws` makes the binary larger.
`worker --server` needs the same setting: it is the worker that has the containers. There only an object store helps, as no
route reaches a folder on the worker's disk. So a worker ignores the folder that the image sets, and warns at the start about
one that the user set.

## Decisions

1. **Routes on containers and on agent runs, not one generic log route.** Alternative: `/actors/{type}/{key}/log` for
   any actor. The core knows no logs, and only containers have one.
2. **The node says what it can see; it does not proxy.** Alternative: nodes that call each other. It needs a URL per
   node, a token between nodes and a network where each reaches each. An object store with an archiver gives nearly the
   same for free.
3. **Ask the runtime where a container is, not the pin.** Alternative: the pin, as the transcript does. See above.
4. **A page and a stream, two routes.** Alternative: one route that looks at `Accept`. The generated TypeScript types
   have one shape per route, and a script wants a page.
5. **An opaque position with both the line number and the runtime's cursor.** Alternative: the line number alone. A
   live line on a node without a store has none, and Docker cannot seek to one.
6. **A `worker` token reads one job and its log. All else needs `read`:** the lists, stored files, agent runs and transcripts.
   A script that starts a container must see its log with the same token. Files, patches and sessions are more than a worker's
   leases show it, and keys are easy to guess. A program that needs them holds a token with `read,worker`. The transcript
   needs `operator` today.
7. **Two projections.** Alternative: `GET /actors/states?prefix=`. It has no filter on status, orders by address, and
   sends every state whole.
8. **Live usage as a field of the run.** Alternative: a route of its own. One fewer call for the page that shows it.
9. **`GET /agent-types` gives every catalog.** Alternative: a route per type. A form must first know the types.
10. **A new method on `RunPolicy`, `None` by default.** Alternative: the routes take a `Catalog`. Then a host with a
    policy around the catalog could not use them.
11. **Orphans at `/container-orphans`.** Alternative: `/containers/orphans/…`, which can be a job of the type `orphans`.

New problem types: `no-such-file`, `container-runtime-unavailable`, `output-store-unavailable` and `not-an-orphan`. They
go into the examples of `Problem.type`.

## Left out

- **Start, stop and remove of a container.** `PUT /actors/{type}/{key}` and its messages `Start`, `Stop`, `Remove` do it.
- **A route that starts an agent run, and one that checks a spec first.** The flow start does both. Its check is the
  run itself, and a refused run costs nothing.
- **Routes for the patch and the artifacts.** The files routes serve them.
- **Files of a running container.** They are stored at the end. `copy_out` could read them, but only on one node, and
  half written.
- **Deleting stored logs and files, and listing those of deleted jobs.** The store keeps names as hashes and cannot list
  them. The retention deletes them.
- **Search in a log, a filter by time, a plain-text download, range requests, a zip of all files.** The whole log is at
  most 64 MiB: page through it and use `grep`.
- **CPU, memory, networks, volumes, exec.** That is Docker's own API. An exec route would be a shell on the host's
  Docker behind a bearer token.
- **Changing the catalog.** It is the host's config, in its repository.
- **Bulk routes.** Many jobs are stopped through their flows or by bulk calls on actors.

## Risks

- A log, a transcript, a stored file and a prompt can hold secrets. The scope `read` opens all of them. The guide must
  say that `read` is not harmless. A `worker` token opens the log of any job whose key it knows.
- The stock server starts to use disk by default in its image: up to 64 MiB of log per job, for 30 days.
- The equality check in `replace_rows` touches the core's projections. Without it the list of containers costs a row
  write and a hint per running container every 2 seconds.
- Not measured: how `follow_logs` behaves with 32 followers on one daemon, and how long `list` takes with hundreds of
  containers. Both need a test in Docker.
