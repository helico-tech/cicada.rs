# Docs handoff for transcript-retry-progress

Version: 0.40.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`AgentRuns::transcript` could keep retrying a failed log read after an ended run's transcript file was absent,
or a failed follow after it got the stored cursor. Both now stop on the sixth consecutive failure. A terminal
error releases the follow slot before the viewer receives the error, even if it keeps the stream.

In `crates/cicada-agents/tests/transcript.rs`, `the_fallback_log_gets_five_retries` and
`the_route_reports_the_fallback_log_failure_once` check the waits, recovery and the sanitized HTTP failure.
`six_failed_opens_free_the_follow_slot` and `a_follow_that_breaks_before_a_line_can_be_the_sixth_failure`
cover opening a follow. `stored_and_followed_lines_restart_the_backoff` and
`an_empty_stored_only_poll_restarts_the_backoff` cover recovery and the run ending during a retry.

## 1. Count failures until a read advances

**Where.** `docs/guide/agents.md`, `Reading a transcript`, the bullet about retries.

**Text.** The reader retries an unavailable actors' store, `Unavailable` from the output store,
`DaemonUnavailable` from the runtime or a broken follow after 1, 2, 4, 8 and 16 seconds. These failures
count together. Reading a new stored or followed line resets the count, even if the viewer skips the line.
When the reader polls the stored log alone, even an empty poll resets it. Looking up the run or container,
finding no transcript file, reading the cursor or an empty page before a follow, and opening a follow all
leave the count unchanged. The sixth consecutive failure, or any other error at once, ends the stream
and frees its follow slot. To resume in Rust, pass the last `seq` plus one to `AgentRuns::transcript` because
`from_seq` is inclusive.

**Caveats.** The waits total 31 seconds, plus the time the reads take. The call itself still fails immediately
on an invalid key or failed first lookup. HTTP still gives one `failed` event without `end` on a reader error.

## Blocking

None.

## Status

The guide text above is proposed for the docs session. Rustdoc and the generated OpenAPI version are updated.
The 31 transcript tests passed, as did all 261 tests of `cicada-agents` with all features, 16 OpenAPI tests
after regeneration, 18 skill tests, formatting, Clippy for all targets and features of `cicada-agents` with
warnings denied, and strict OpenSpec validation.
