# Design

`agent-transcripts`' reader over HTTP, for a screen in a browser: a router that a host merges, serving a run's events
from a `seq` as Server-Sent Events that resume. Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **A router the host merges.** A new feature `http` of `cicada-agents` (off by default; `axum` from the workspace)
   adds `AgentRuns::transcript_router(system) -> axum::Router` with one route,
   `GET /agent-runs/{R::TYPE}/{key}/transcript`: the host type's name is a literal segment, so the routers of two host
   types merge without a clash. The host merges it with `App::http`. Not taken: a route in `cicada-axum`, which knows
   no agents; a route of the actor API itself, which would need `cicada-axum` to depend on `cicada-agents`.

2. **Auth is the host's** (to decide). Routes a host merges are not checked by `App::tokens` (ADR 0087), and this one
   follows that rule rather than amend it: the rustdoc and the guide say that a transcript holds the agent's work and
   its tools' answers, so the host merges it under its own auth layer, or only when `HttpContext::token_check` is off
   and `serve` listens on loopback. Not taken: a way to merge host routes under the token check (an amendment of ADR
   0087 for one route; it can come when a second route needs it); a required guard argument (an API of its own for
   what a layer does).

3. **The wire.** Unlike `GET /changes`, a transcript can be read again, so its events carry their `seq`:
   - `id: <seq>`, `event: event`, `data:` the raw event line, one per event in `seq` order;
   - the start is `?from=<seq>` (default 1); a `Last-Event-ID` header, which `EventSource` sends when it connects
     again, wins and starts after it;
   - at the transcript's end, `event: end` with `{}`, and the response ends; a page closes its `EventSource` on it, or
     it connects again and gets `end` at once;
   - the reader's error item becomes `event: error` with `{"message"}` and the response ends, so `EventSource`
     connects again from its last `id`;
   - the same keep-alive as `GET /changes`; an absent run is `404` before the stream starts, a `from` that is not a
     number `400`.

4. **The cap** of 32 follows is the reader's (`agent-transcripts` decision 3): a viewer past it reads the store, more
   slowly, and the route says nothing of it.

## Breakage

- Nothing breaks: a new feature and function. The route is the host's, so it is not in `docs/openapi.json`. Tested in
  `cicada-agents` with the router called in-process, on the fake runtime; `AgentRunDockerTest` gets no step, as the
  reader's own step covers the follow.
- Handoff: the route in the agents guide: merging it, the auth rule of decision 2, the events and how a page resumes
  and ends.
