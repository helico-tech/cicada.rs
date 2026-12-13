# Docs handoff for transcript-failed-detail

Version: 0.37.1, unreleased. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The `failed` event of the transcript route (`AgentRuns::transcript_router`, `crates/cicada-agents/src/route.rs`) no
longer carries the `TranscriptError`'s own text, which could name an output store's bucket and path, a database's
error or a Docker message. Its shape stays `{"message": …}`; the message names only the kind of failure:

| Failure | `message` |
| --- | --- |
| The output store | `the output store failed; see the node's log` |
| The container runtime | `the container runtime failed; see the node's log` |
| The follow of the container's log | `the follow of the container's log failed; see the node's log` |
| The actors' store (also the run's lookup) | `the actors' store failed; see the node's log` |
| The run's key or state | `the run could not be read; see the node's log` |

The route now logs the error itself, once per `failed` event, with the fields `runs` (the run type) and `run` (the
run's address) and the error's full text: at `warn` when the actors' store answers unavailable, as `cicada-axum` logs
it, at `error` for the rest. Before, nothing logged it. `AgentRuns::transcript` still yields the `TranscriptError` with
its full text to a host's own Rust code. No public item, contract or schema changes.

Proven by `crates/cicada-agents/tests/transcript.rs`: `the_route_ends_with_failed_on_a_reader_error` (an output store
error whose text names a bucket: the event holds the kind's exact message and not the bucket; the log holds it at
`ERROR` with the run type and address) and `the_route_answers_a_failed_lookup_with_one_failed_event` (a closed store:
`200`, the one exact event, and a `WARN` line with the store's text and the run's address). The rustdoc of
`transcript_router` ("The wire.") lists the messages.

## 1. The `failed` event's message

**Where.** `docs/guide/agents.md`, `A transcript over HTTP`, the list under `The wire.`, the item that starts `The
reader's error`.
**Text.** After the first sentence of that item: the message names only the kind of failure, never the error's own
text: `the output store failed`, `the container runtime failed`, `the follow of the container's log failed`, `the
actors' store failed` or `the run could not be read`, each followed by `; see the node's log`. The node logs the error
with the run type and the run's address, once per `failed` event: a warning when the actors' store is unavailable, an
error otherwise. A host's own route that calls `transcript` gets the full `TranscriptError` and decides itself what to
show.
**Caveats.** The messages are for people and may change: a page shows them and does not match on them. A page whose
stream keeps failing connects again about every 3 seconds, so a lasting failure logs about that often per open page.

## Blocking

None.

## Status

Checks run: listed in the change's report and task 2; all passed. The text above is proposed; the guide is not
written yet.
