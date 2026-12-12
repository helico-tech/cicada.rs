Verdict: not yet

## Blocking

B1. design.md 3, "Running on this node": the follow loop can drop the tail. A follow ends on a read error; if the container exits meanwhile, inspect says ended and the stream ends cleanly without the lines after the last cursor. "Missing ... while the run runs" has no exit once `remove` took the container. Fix: when the loop stops and the container ended or is missing, read "as ended" from the last `seq`. Add a scenario.

B2. A running run without its container yet (check, permit, place) has no path: its pin is unknown, and "never made" gives an empty, ended stream. Fix: poll as elsewhere until it exists; empty once the run ended without one.

B3. Which errors end the stream is open: "its limit" names nothing (the archiver retries forever). Decide, e.g. `Invalid`/`Other` at once, others after `max_errors` in a row; add a scenario. Both backoff rules are private in `cicada-containers`: copy one, or open it and add the crate to `Crates:`.

## Notes

1. `sandbox-door-llm` lands first with a door container: name the transcript's container (`R::CONTAINER_TYPE`) and whether the door's log is archived.
2. Upgrade: logs stored by 0.36 nodes hold `delta`s; let the reader drop `delta` and stderr lines from the store.
3. Proposal stale: "follower ... seq check"; agent-run note 4.
4. Elsewhere waits up to two intervals. Say where the reader gets `ArchiveSettings` without `archiver()`. ADR 0103 should also supersede 0097's `TranscriptStore` trait and ready-made lines.
5. Handoff misses `docs/architecture.md` ("No door or transcript store yet"; the `cicada-agents` row).

## Questions

Q1. Cap follows per node, as each viewer holds a Docker stream? Pick: yes, in `agent-transcript-route`; past it, read as elsewhere.

## Not checked

No build or tests; earlier reports unread; FakeRuntime's follow.
