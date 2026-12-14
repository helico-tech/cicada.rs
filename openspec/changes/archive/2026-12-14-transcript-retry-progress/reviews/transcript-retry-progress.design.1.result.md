Verdict: ready for tasks

## Blocking findings

None. The reset rules cover both premature resets in Reader::look and Reader::ended. Rechecking the run during backoff preserves recovery when it finishes. The adjacent executor changes do not touch the transcript reader.

## Notes

- In the docs handoff, flag docs/guide/agents.md, “Reading a transcript”. It explicitly says any successful output-store read resets the count. Replace that with the progress rules, including a successful empty stored-only poll. Clarify the same distinction in the public TranscriptError comments since a mixed sequence can end with the first error of its kind.
- For decision 2, test five failed opens followed by a successful open that breaks before its first line. FakeRuntime::fail_follows can produce this. Expect TranscriptError::Follow immediately on that break. This distinguishes opening from making progress.
- For decision 3, keep the raw Transcript alive after receiving Err while testing slot reuse. The Viewer helper polls again and drops it, masking a retained permit. On HTTP, read_body includes keep-alive comments during the 31-second backoff. Count only named events when asserting a single failed event.

## Questions for the owner

None.

## Checks and limits

OpenSpec strict validation passed. I reviewed the design, source, tests, current spec, relevant ADRs and neighboring proposals. I did not run Rust tests or exercise Docker.
