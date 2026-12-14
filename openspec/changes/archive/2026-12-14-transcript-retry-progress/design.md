# Count transcript failures until the reader makes progress

## Decisions

1. Preserve the existing one consecutive-error counter in `Reader`. The attempt includes the
   preliminary lookups. A missing transcript file, a fresh log cursor, a run or container lookup and
   opening a follow are only preparation. None clears the count. Otherwise each recovery through
   Look can turn the sixth failure back into the first. Keep rechecking the run so it can finish
   during a broken follow, in line with ADR 0103.

2. Reset on a stored page that advances the line position (even if all lines are filtered), on a
   successful poll of the stored log as the reader's final source for that poll, or on a followed
   line. Reaching the end of the run with its file or its fallback log still finishes normally.
   Reading no new lines in preparation for a follow is not progress. A follow that opens and breaks
   before its first item must count towards the same limit. Keep normal polling, empty follow ends,
   startup conflicts and Unsupported fallback distinct from retryable errors. No new timers.

3. Keep the existing error classification and terminal error value. The sixth consecutive failure
   ends the reader after waits of 1, 2, 4, 8 and 16 seconds. Release any held follow permit on
   terminal error before handing the item to the caller, even if it retains the stream without
   polling again. An HTTP client gets one sanitized failed event without an end event. The existing
   cap, cursor, sequence filtering, redaction and initial lookup error behavior stay intact.

## Verification and docs

Inject faults by operation so a successful precursor is visible. Use virtual time and assert
elapsed backoff, terminal errors, recovery and follow capacity. No change to contracts, protocol,
guarantees or configuration. No doc block, link, guarantee row or skill route breaks. The handoff
can clarify the retry limit in the agents guide.
