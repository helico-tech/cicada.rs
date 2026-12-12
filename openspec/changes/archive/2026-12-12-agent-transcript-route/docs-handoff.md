# Docs handoff for agent-transcript-route

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A run's transcript over HTTP, for a screen in a browser. New public item in `cicada-agents`:

- `AgentRuns::transcript_router(&self, system: &ActorSystem) -> axum::Router`: one route,
  `GET /agent-runs/{R::TYPE}/{key}/transcript`, serving `AgentRuns::transcript` as Server-Sent Events. The type's name
  is a literal segment, so the routers of two host types merge without a clash.
- `axum` is now a dependency of `cicada-agents` (no feature).

Proved by the tests `the_route_gives_a_late_viewer_every_event_then_end`, `the_route_resumes_after_the_last_event_id`,
`the_route_streams_a_running_runs_events`, `the_route_ends_with_failed_on_a_reader_error`,
`a_client_that_goes_away_frees_its_follow`, `the_route_answers_404_for_an_absent_run`,
`the_route_answers_a_failed_lookup_with_one_failed_event`, `the_route_answers_400_for_bad_numbers`,
`the_route_answers_404_for_a_refused_key` and `the_route_finds_a_run_by_its_key_encoded_once` in
`crates/cicada-agents/tests/transcript.rs`, one per scenario of `specs/agent-run`. The route is the host's, so it is
not in `docs/openapi.json`.

## 1. Serving a transcript to a browser

**Where.** `docs/guide/agents.md`, a new section `A transcript over HTTP`, after `Reading a transcript` (the section of
the `agent-transcripts` handoff).
**Text.** `runs.transcript_router(&system)` gives a router with `GET /agent-runs/{type}/{key}/transcript`, which the
host merges with `App::http` (or into its own axum app). Call `archiver` first: the router copies the readers'
interval when it is built. The block, from the rustdoc example of `AgentRuns::transcript_router` in
`crates/cicada-agents/src/run.rs`:

```rust
/// The host's own check of a browser's session cookie.
async fn signed_in(request: Request, next: Next) -> Result<Response, StatusCode> {
    match request.headers().get(header::COOKIE) {
        Some(cookie) if is_session(cookie) => Ok(next.run(request).await),
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}

let mut runs = AgentRuns::<FactoryRuns>::new(policy, runtime, ContainerSettings::new("agent-")?, outputs);
// First: the router copies the archiver's interval.
let archiver = runs.archiver(ArchiveSettings::new())?;
let app = App::new()
    .http(move |router, system| router.merge(runs.transcript_router(system).route_layer(middleware::from_fn(signed_in))));
```

As a guide doctest, the `App` part needs the `AgentRuns` built in the same block; the rustdoc example compiles the
router with `route_layer` and no `App`.

**Auth.** The router checks nothing, and `App::tokens` does not cover routes a host merges (ADR 0087). A transcript
holds the agent's work and its tools' answers, so merge the router only under an auth layer of the host's own that a
browser can pass. A browser's `EventSource` sends no `Authorization` header: that layer takes a cookie, or the page
reads the stream with `fetch` and sends its own header. Listening on loopback is no protection (ADR 0090: DNS
rebinding reaches it), so give no loopback-only example such as `App::http_with`'s. A host that merges a dashboard on
loopback without auth of its own (Factory) adds auth before it merges this router; a route of the host's own that
calls `transcript` needs the same auth.

**The wire.**

- Each event: `id: <seq>`, `event: event`, `data:` the event's JSON line as the agent container wrote it, in `seq`
  order.
- The start: `?from=<seq>` (1 without it). A `Last-Event-ID` header, which `EventSource` sends when it connects again,
  wins: the stream starts after it.
- At the transcript's end: `event: end` with `data: {}`, and the response ends. A page closes its `EventSource` on it.
- The reader's error: `event: failed` with `{"message": "…"}` (not `error`, which `EventSource` fires itself), and the
  response ends; `EventSource` connects again from its last `id`. A failed lookup of the run in the actors' store (for
  example the store `Unavailable`) is a `200` with that one event, so `EventSource` connects again rather than give up
  on a `5xx`.
- Before the stream: a key that does not decode (`%FF`), a key the run type refuses (`.`) and an absent run are `404`
  with the problem type `urn:cicada:problem:not-found`; a `from` or `Last-Event-ID` that is not a whole number is `400`
  `urn:cicada:problem:bad-request`. Both bodies are the core's `Problem` as `application/problem+json`. The key is
  percent-encoded once, as on `/actors/{type}/{key}`: the run `team/r1` is `/agent-runs/<type>/team%2Fr1/transcript`.
- A `: keep-alive` comment each 15 seconds without output; `Cache-Control: no-cache` and `X-Accel-Buffering: no`, as
  on `GET /changes`.

A page in a browser:

```js
const source = new EventSource(`/agent-runs/factory.agent-run/${encodeURIComponent(key)}/transcript`);
source.addEventListener("event", (e) => show(JSON.parse(e.data)));   // e.lastEventId is the seq
source.addEventListener("end", () => source.close());
source.addEventListener("failed", (e) => note(JSON.parse(e.data).message));   // EventSource connects again
```

**Caveats.**

- A page that ignores `end` connects again about every 3 seconds and reads the whole transcript file each time.
- Event text comes from the agent (tool answers, web pages): a page shows it as plain text, never as HTML.
- The router shares the cap of 32 follows (`MAX_FOLLOWS`) with `transcript` on the same `AgentRuns`: a viewer past it
  reads the store, more slowly, and the route says nothing of it. A response that ends, a client that goes away
  included, drops its reader and frees its follow place.
- The live path is fast only when the node that serves the browser runs the run's container. With placement on worker
  nodes, a viewer reads the store and waits about two intervals for an event.
- From `agent-transcripts`' code review: "six errors in a row" counts until a read of the output store or a followed
  line succeeds, so separate hiccups on a quiet run add up; a run that timed out may show `done` before the last of its
  log is stored, so a viewer then gets the stored log without its tail and reads it whole when it connects again; a
  viewer after the end reads the whole `/out/transcript.jsonl` into memory.

## 2. The map rows

**Where.** `docs/architecture.md`, the `cicada-agents` row of the crates table; `AGENTS.md`, the `crates/cicada-agents`
row of the map.
**Text.** Add the transcript router: "`AgentRuns::transcript_router`, an axum router the host merges, with
`GET /agent-runs/{type}/{key}/transcript` serving a run's transcript as Server-Sent Events that resume from a `seq`;
no auth of its own (ADR 0087)". In `AGENTS.md`, add `route` (the transcript's router) to the module list and `axum` to
the dependencies ("depends on `cicada-actors`, `cicada-containers`, `cicada-sandbox` (without its `cli` feature) and
`axum`").
**Caveats.** None.

## Blocking

None.

## Status

Passed: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
`cargo test -p cicada-agents --all-features` (69 tests and 6 doctests); `cargo test --workspace` (4747 passed, 0
failed, without PostgreSQL); `cargo test -p cicada-examples --test docs` (11) and `--test skill` (18);
`cargo deny check advisories`; `openspec validate agent-transcript-route --strict`. All prose above is proposed text;
nothing protected was edited, and no doctest, link, guarantee row or skill route waits on it.

## From the code review (`agent-transcript-route.code.1`)

- A client that goes away frees its follow place at the next write that fails, at most one 15-second keep-alive
  later: say "within about 15 seconds".
- A browser's `EventSource` connects again after a delay of its own (Chromium 3 s, Firefox 5 s): say "every few
  seconds", not "about every 3 seconds".
