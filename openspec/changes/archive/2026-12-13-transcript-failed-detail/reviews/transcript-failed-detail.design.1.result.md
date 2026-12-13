Verdict: ready for tasks

## Blocking

None.

## Notes

1. **Decision 2's precedent is wrong.** `cicada-axum` logs `StoreError::Unavailable` at `warn`, not `error` (`crates/cicada-axum/src/problem.rs`, `ApiError::render`), and "The lookup fails" is exactly `Unavailable`. The same crate's tools route also throttles its 503 log to once a minute (`tools.rs`, `log_unusable`). My pick: match `cicada-axum`, so `warn` for an unavailable actors' store on the lookup and `error` for the rest. Otherwise keep `error` and drop the parity claim.
2. **Log the address, not the decoded key.** A key is any non-empty text, a newline included (`ActorAddress::of`). The `fmt` layer of `tracing-subscriber` 0.3.23 escapes ANSI codes but not `\n`, so `key = %key` lets a client write fake log lines. Log `run = %address` (percent-encoded), as `run.rs` already does.
3. **The spec's lookup scenario does not test the new rule.** Add the message `the actors' store failed; see the node's log` and the log line, as "A reader error" does.
4. **The existing lookup test is too weak.** `the_route_answers_a_failed_lookup_with_one_failed_event` (`tests/transcript.rs`) checks `starts_with("the actors' store")`, which the new text also passes. It should check the exact message and that the store's own text is absent. `the_route_ends_with_failed_on_a_reader_error` checks the old text, so it changes too.
5. **Say the texts are for people.** "A page can tell the kinds apart" invites pages to match on these strings. The rustdoc of `transcript_router` (`run.rs`, "The wire") should list the messages and say they are not stable.

## Questions for the owner

None.

## Not checked

- I built nothing and ran no tests.
- I did not check browsers' reconnect delay (the "about 3 seconds").
- Of the consumers, I only searched Factory for the message texts and found no match. I did not search skynet.
