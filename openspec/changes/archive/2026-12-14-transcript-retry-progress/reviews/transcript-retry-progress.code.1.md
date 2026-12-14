---
id: transcript-retry-progress.code.1
kind: code
change: transcript-retry-progress
round: 1
base: 8b0115e591d058ea59f36e60ba9e3940df4a4ebb
head: 2cbe22a1550f70746ba0f349147f8b81e363ba26
built-by: gpt-6.3-astra
requested: 2026-12-14T16:13:38+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done transcript-retry-progress.code.1 <file>`.

## Note from the requester

Version: 0.40.2

All three tasks complete. The fallback log now gets five retries over 31 seconds. The sixth failure ends the stream and produces one sanitized HTTP `failed` event without `end`. Preliminary reads and follow setup preserve the count. New stored or followed lines and successful stored-only polls reset it. Terminal errors release the slot immediately. Updated rustdoc, docs handoff, changelog, version files and generated OpenAPI for 0.40.2.

All checks passed with zero failures. The 31 transcript tests also passed within 261 all-feature `cicada-agents` tests. OpenAPI passed 16 tests on regeneration and 16 on recheck. Skills passed 18. Formatting, crate check, Clippy and strict OpenSpec validation passed. PostgreSQL URL was set. Workspace checks and gate deferred to the batch per ADR 0083.

Example from the_fallback_log_gets_five_retries in tests/transcript.rs

```rust
node.store.logs.fail(OutputErrorKind::Unavailable, 6);
let started = tokio::time::Instant::now();
let mut transcript = node.transcript("r1", 1).await.unwrap();
let error = transcript.next().await.unwrap().unwrap_err();
assert!(matches!(error, TranscriptError::Outputs(e) if e.kind == OutputErrorKind::Unavailable));
assert_eq!(started.elapsed(), secs(31));
assert!(transcript.next().await.is_none());
```

No design departures, open questions, new concepts or breaking changes. Docs handed off, no blockers.
