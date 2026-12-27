# Orphans and agent runs

Two held parts of the [management API](README.md): two routes in `cicada-containers`, and four for agent runs in
`cicada-agents`. Nothing here is built, but for the transcript's route, which exists without a description. None needs a
migration. The routes of container jobs, their logs and their files are built
([ADR 0132](../../../docs/adr/0132-container-jobs-over-http.md),
[0138](../../../docs/adr/0138-the-log-of-a-container.md),
[0141](../../../docs/adr/0141-the-stored-files-of-a-container-job.md)), and with them the parts that these six would
share. Paths are relative to `crates/`.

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

**For:** one run, with its cost while it runs.

**How:** the journal of the flow gives the stage and the random id of the two containers (step `setup`). The step names
(`permit`, `place`, `door`, `start`, `end`) are the crate's own, so the route reads them where they are made. `usage`
comes from the run's end. While it runs, the door rewrites `/out/usage.json` whole at each change
(`cicada-sandbox/src/door/server.rs`), so `copy_out(<door name>, "/out/usage.json")`, at most 1 file and 1 MiB
(`runtime.rs`), reads it from the running container. It needs no change of the door.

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
default. `Catalog` answers from its config. It gives names, marks, limits, prices and hosts of egress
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

## Decisions

1. **Two projections**, `cicada.container-jobs`, which is built, and `cicada.agent-runs`. Not chosen:
   `GET /actors/states?prefix=`. It has no filter on status, orders by address, and sends every state whole.
2. **Live usage as a field of the run.** Not chosen: a route of its own. One fewer call for the page that shows it.
3. **`GET /agent-types` gives every catalog.** Not chosen: a route per type. A form must first know the types.
4. **A new method on `RunPolicy`, `None` by default.** Not chosen: the routes take a `Catalog`. Then a host with a
   policy around the catalog could not use them.
5. **Orphans at `/container-orphans`.** Not chosen: `/containers/orphans/…`, which can be a job of the type `orphans`.
6. **Agent runs and transcripts need `read`.** Patches and sessions are more than a worker's leases show it, and keys
   are easy to guess. The transcript needs `operator` today.

One new problem type, `not-an-orphan`, goes into the examples of `Problem.type`.

## Left out

- **A route that starts an agent run, and one that checks a spec first.** The flow start does both. Its check is the run
  itself, and a refused run costs nothing.
- **Routes for the patch and the artifacts.** The files routes serve them.
- **Changing the catalog.** It is the host's config, in its repository.
