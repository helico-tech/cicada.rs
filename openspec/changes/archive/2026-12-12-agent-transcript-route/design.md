# Design

`agent-transcripts`' reader over HTTP, for a screen in a browser: a router that a host merges, serving a run's events
from a `seq` as Server-Sent Events that resume. Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **A router the host merges.** `AgentRuns::transcript_router(system) -> axum::Router` (`axum` from the workspace
   becomes a dependency of `cicada-agents`, with no feature, so the workspace's tests and clippy always build it;
   round 1, note 1) with one route,
   `GET /agent-runs/{R::TYPE}/{key}/transcript`: the host type's name is a literal segment, so the routers of two host
   types merge without a clash. The host merges it with `App::http`. Not taken: a route in `cicada-axum`, which knows
   no agents; a route of the actor API itself, which would need `cicada-axum` to depend on `cicada-agents`.

2. **Auth is the host's.** Routes a host merges are not checked by `App::tokens` (ADR 0087), and this one follows
   that rule rather than amend it. The router has no auth of its own: the rustdoc and the guide say that a transcript
   holds the agent's work and its tools' answers, so the host merges it only under an auth layer of its own that a
   browser can pass. A browser's `EventSource` sends no `Authorization` header, so that layer takes a cookie, or the
   page reads the stream with `fetch`. Loopback is no protection (ADR 0090: DNS rebinding reaches it). A host such as
   Factory, which merges its dashboard on loopback without auth of its own, adds auth before it merges the router; a
   route of its own that calls `transcript` needs the same auth (round 1, B2 and Q1, decided in the loop; round 2,
   note 3). Not taken: a way to merge host routes under the token check (an amendment of ADR
   0087 for one route; it can come when a second route needs it); a required guard argument (an API of its own for
   what a layer does).

3. **The wire.** Unlike `GET /changes`, a transcript can be read again, so its events carry their `seq`:
   - `id: <seq>`, `event: event`, `data:` the raw event line, one per event in `seq` order;
   - the start is `?from=<seq>` (default 1); a `Last-Event-ID` header, which `EventSource` sends when it connects
     again, wins and starts after it;
   - at the transcript's end, `event: end` with `{}`, and the response ends; a page closes its `EventSource` on it, or
     it connects again and gets `end` at once;
   - the reader's error item becomes `event: failed` with `{"message"}` (not `error`, which `EventSource` fires
     itself; round 1, note 2) and the response ends, so `EventSource` connects again from its last `id`;
   - the key is decoded as on `/actors/{type}/{key}` (once, ADR 0021); a key that does not decode (`%FF`), a key the
     run type refuses (`.`) and an absent run are `404` before the stream starts, the route mapping axum's own path
     rejection; a `from` or a `Last-Event-ID` that is not a whole number is `400`. Both carry the core's
     `cicada::api::Problem` as `application/problem+json`, with the types `not-found` and `bad-request` (round 2,
     note 1);
   - an error of the run's lookup (the store `Unavailable`) is `200` with one `failed` event, so `EventSource`
     connects again rather than give up on a `5xx` (round 1, B1);
   - the keep-alive of `GET /changes`, repeated here as `cicada-agents` does not see `cicada-axum`'s constant: a
     comment every 15 seconds, with `Cache-Control: no-cache` and `X-Accel-Buffering: no`.

4. **Shared with the reader.** The router holds the same `AgentRuns` state as `transcript`, so it shares its cap of
   32 follows: a viewer past the cap reads the store, more slowly, and the route says nothing of it. It copies the
   interval when it is built, so its rustdoc tells the host to call `archiver` first (round 2, note 2). A response
   that ends, the client gone included, drops its reader and frees its follow place.

## Breakage

- Nothing breaks: a new function and a dependency. The route is the host's, so it is not in `docs/openapi.json`. Tested in
  `cicada-agents` with the router called in-process, on the fake runtime; `AgentRunDockerTest` gets no step, as the
  reader's own step covers the follow.
- Handoff: the route in the agents guide: merging it, the auth rule of decision 2 (a cookie or `fetch`; no
  loopback-only example such as `App::http_with`'s), the events and how a page resumes and ends; a page that ignores
  `end` connects again about every 3 seconds and reads the whole transcript file each time; event text comes from the
  agent (tool answers, web pages), so a page shows it as plain text; the live path is fast only when the browser's
  node runs the container, and with placement on worker nodes a viewer waits about two intervals. The `cicada-agents`
  rows of `docs/architecture.md` and of the `AGENTS.md` map gain the router and `axum` (round 2, note 5).
- From `agent-transcripts`' code review, for the same handoff: "six errors in a row" counts until a read of the output
  store or a followed line succeeds, so separate hiccups on a quiet run add up; a run that timed out may show `done`
  before the last of its log is stored, so a viewer then gets the stored log without its tail and reads it whole when
  it connects again; a viewer after the end reads the whole `/out/transcript.jsonl` into memory.

## Design review

Round 1 (`agent-transcript-route.design.1`, not yet): B1 the lookup's error, the key's decoding, a bad
`Last-Event-ID` and `from`, with scenarios; B2 the auth rule without the loopback clause. Notes taken: no feature, the
event `failed`, the shared cap and interval, the keep-alive repeated, the live path's node. Q1 decided in the loop: a
host without auth of its own does not merge the router. Round 2 (`agent-transcript-route.design.2`, ready for tasks):
notes taken: keys that do not decode or are refused are `404`, the problem bodies, the interval copied at build, a
host's own route needs the same auth, a closed response frees its follow, the handoff's warnings and rows, the
proposal's Why.
