# Design

The transcript route (`crates/cicada-agents/src/route.rs`, `failed`) sends `{"message": <TranscriptError's text>}`,
which carries the text of the store or runtime error inside it (an object store's bucket and path, a database's
error, a Docker message), and logs nothing. `cicada-axum` sends a generic detail and logs the error
(`crates/cicada-axum/src/problem.rs`). Version: the unreleased one; nothing breaks.

## Decisions

1. **The kind, not the text.** `failed` sends one fixed message per variant of `TranscriptError`: `the output store
   failed`, `the container runtime failed`, `the follow of the container's log failed`, `the actors' store failed`, `the
   run could not be read`, each followed by `; see the node's log`. A person reading the page can tell the kinds apart
   and nothing of a store's own text reaches it; the rustdoc of `transcript_router` lists the messages and says they are
   for people and may change, so a page does not match on them (round 1, note 5). Not taken: one message for all, which
   hides what an operator looks for first; the variant's inner text with a filter, which cannot know what a backend puts
   there.

2. **Logged where it is sent.** Before it sends `failed`, the route logs the error with the run type's name and the
   run's address (`run = %address`, percent-encoded as `run.rs` logs it; the decoded key can hold a newline that would
   forge a log line, note 2), once per `failed` event. The level follows `cicada-axum`'s `problem.rs`: `warn` for the
   actors' store answering unavailable, `error` for the rest (note 1). A page whose stream fails connects again about
   every 3 seconds, so a lasting failure logs about that often per open page, as a failing request does on the actors'
   API. Not taken: a throttle as the tools route's once a minute for its `503`, which is more than a log per failed
   stream needs.

3. **The library API stays.** `AgentRuns::transcript` still yields the `TranscriptError` with its full text to a host
   that reads it in Rust; only the HTTP route hides it. The rustdoc of `transcript_router` says what `failed` carries.

## Tests

Route tests in `cicada-agents` (the existing transcript route tests, with a `MemoryOutputStore` or a fake runtime that
fails with a marker text): the `failed` event holds the kind's exact message and not the marker; the log holds it (a
`tracing` test subscriber, as other crates' log tests do); the lookup's failure the same. The tests
`the_route_answers_a_failed_lookup_with_one_failed_event` and `the_route_ends_with_failed_on_a_reader_error` in
`crates/cicada-agents/tests/transcript.rs` check the exact new text and that the store's text is absent (note 4).

## Breakage

None: the event's shape stays `{"message": …}`, only its text changes. Handoff: the agents guide's line on `failed`
gives the messages and points to the node's log.

## Design review

Round 1 (`transcript-failed-detail.design.1`, ready for tasks): notes taken: `warn` for an unavailable actors' store
as `cicada-axum` logs it, the run's address in the log, the lookup scenario names the message and the log, the two
existing tests check the exact text, the messages listed as for people.
