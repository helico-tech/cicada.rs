# Design

The transcript route (`crates/cicada-agents/src/route.rs`, `failed`) sends `{"message": <TranscriptError's text>}`,
which carries the text of the store or runtime error inside it (an object store's bucket and path, a database's
error, a Docker message), and logs nothing. `cicada-axum` sends a generic detail and logs the error
(`crates/cicada-axum/src/problem.rs`). Version: the unreleased one; nothing breaks.

## Decisions

1. **The kind, not the text.** `failed` sends one fixed message per variant of `TranscriptError`: `the output store
   failed`, `the container runtime failed`, `the follow of the container's log failed`, `the actors' store failed`,
   `the run could not be read`, each followed by `; see the node's log`. A page can tell the kinds apart and nothing
   of a store's own text reaches it. Not taken: one message for all, which hides what an operator looks for first; the
   variant's inner text with a filter, which cannot know what a backend puts there.

2. **Logged where it is sent.** Before it sends `failed`, the route logs the error at `error` with the run type's name
   and the run's key, as `cicada-axum` logs an unexpected failure: once per `failed` event. A page whose stream fails
   connects again about every 3 seconds, so a lasting failure logs about once per 3 seconds per open page, as a
   failing request does on the actors' API. Not taken: a throttle, which is more than one route needs; `warn`, as the
   store errors here are the same ones `cicada-axum` logs at `error`.

3. **The library API stays.** `AgentRuns::transcript` still yields the `TranscriptError` with its full text to a host
   that reads it in Rust; only the HTTP route hides it. The rustdoc of `transcript_router` says what `failed` carries.

## Tests

Route tests in `cicada-agents` (the existing transcript route tests, with a `MemoryOutputStore` or a fake runtime that
fails with a marker text): the `failed` event holds the kind's message and not the marker; the log holds it (a
`tracing` test subscriber, as other crates' log tests do); the lookup's failure the same.

## Breakage

None: the event's shape stays `{"message": …}`, only its text changes. Handoff: the agents guide's line on `failed`
gives the messages and points to the node's log.
