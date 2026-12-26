# 0136. Cancel or retry many flow runs in one call

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M09). Builds on [ADR 0128](0128-the-list-of-flow-runs.md),
[ADR 0133](0133-why-a-flow-run-is-stuck.md) and
[ADR 0135](0135-dismiss-failures-and-retry-by-the-list.md), whose bulk retry by filter gets the same limit of time. No
guarantee, stored format or schema changes.

## Context

After a bug that failed 200 runs, each run needed its own `POST …/retry`. A bulk retry of messages does not help: the
turn that ended such a run succeeded, so there is no failed message.

## Decision

- **`POST /flows/bulk-cancel` and `POST /flows/bulk-retry`** act on at most 1000 runs per call and answer
  `{"affected": …, "more": …, "complete": …}`. `complete` is false when the list that a filter reads was still being
  built, as in `GET /flows`: then runs may be missing.
- **A body names `runs`, or gives a filter**: `prefix`, `labels`, `stuck`, and for a retry `endedSince` and
  `endedUntil`. They mean what they mean in `GET /flows`, which gets `endedUntil` too. Both forms together, none, and
  `stuck` alone are a `400`, so no slip acts on every flow. An unknown field is a `400` too.
- **Only what one call for one run would do.** A cancel takes runs that are `running`. A retry takes failed runs that
  can be retried, and with `stuck: true` the stuck ones; `runs` may be of both kinds. Every other run is skipped and not
  counted. The state of the run decides, not its row in the list, which can be a moment behind.
- **The id of each message is a hash** of the action, the run, its creation and its number of retries, and for the
  `Continue` of a stuck run of the message it lost. So a repeat of a call finds the message there and sends nothing.
  When that message failed, was cancelled or was purged, it did nothing. The next id then holds the id of that outcome,
  so the run gets one new message, and again only one. A copy that an operator sent of it counts in its place.
- **A run that has a `Cancel` or a `Retry` before it already is skipped**, whoever sent it.
- **A stuck run gets its last message again**, as `POST …/retry` does it, with the mark on the outcome (ADR 0133).
- **The call pages through the list** until it has acted on 1000 runs or no row is left. A client waits 10 seconds
  by default, and 1000 messages can take longer than that. So after 5 seconds a call stops at the next run that it could
  act on, once it has acted on one. `more` is true only then or after 1000 runs, so runs that it skips never keep a loop
  on `more` going. They do not stop the call either: one that walks many of them and finds few can take longer than 5
  seconds.
- **`endedUntil` makes a loop on `more` end** while the cause is not mended. A run that fails again is a failed run
  again, and the newest go first: without an end 1000 such runs would be retried for ever, and the older ones never.
  `endedUntil` is not included, as `until` of the messages. It leaves out a run that ended again at that time or later,
  by its state and not by the list, and one whose `Retry` failed then.
- **A cancel by filter skips a run whose last `Cancel` failed**, does not count it and goes on to the younger ones.
  The turn that failed left the run as it was, `running` and among the oldest, so that 1000 such runs would be asked for
  ever and the younger ones never. The failure stands in the list of outcomes. Once the code is mended, a bulk retry of
  messages sends it again, or a call that names the run in `runs`, which always asks. The failure counts for the state
  it left: a run that has taken another turn since, by the time of its last turn, is asked again. A `Cancel` that was
  itself cancelled or purged is sent again, as above. A failed `Cancel` of `POST …/cancel` does not count, so a filter
  still asks such a run once.
- **A bulk retry of messages by filter** stops after 5 seconds too; its `until` is the end of such a loop. By `ids` it
  does not stop, as a repeat would send those again.
- **A cancel takes the oldest runs first, a retry the newest first**, by their creation, also for `runs`, whatever the
  order in the body. A parent whose child was cancelled before it would take that for the answer of the child and go on.
  A child that is retried before its parent has its new end when the parent asks for it. The list orders by whole
  milliseconds, so the runs of a page are sorted by their exact creation. Only runs of one millisecond on both sides of
  the end of a page, which holds 1000 rows, still go by address.
- **A state that is no flow's skips the run** with a warning, and the others still get their message.
- **Both take an `operator` token**, as the bulk calls on messages: one call reaches the runs of every flow. So each
  call has its line in the audit log.

## Consequences

- One call is not one transaction. A call that fails half way keeps what it did, and repeating it goes on.
- `runs` works without the projection. A filter without it is a `404 no-such-projection`.
- While the list is being built (`complete: false` in `GET /flows`), a filter misses the runs that are not in it yet.
- **Without `endedUntil` a loop on `more` may never end** while the cause is not mended, and does not reach the older
  runs. That is also so with `stuck: true`, and for `runs` when one call does not finish them: neither takes an end.
- A run whose saved input no longer fits its type gets its `Retry`, and that turn fails. The run says `failed` as
  before, with its first end. The next call sends it another message, unless the first failed at `endedUntil` or later.
- No run is out of reach of a bulk cancel. After a failed `Cancel` a filter skips the run until it takes another turn or
  the retention removes the outcome, and `runs` always asks it. When that failure was dismissed, a bulk retry of
  messages by filter skips it too, and `runs` or a retry by its id is the way.
- A run that ended before Cicada saved the time of the end has none, so `endedSince` and `endedUntil` leave it out.
- Every run that could fit costs a few reads of the store. Those that the list says cannot be retried cost none.

## Not chosen

- An end for stuck runs: `since` of a stuck run can be unknown, and is then no time to compare with.
- A default for `endedUntil`: each call of a loop would take its own time, so that the loop still had no end.
- A filter by `type`: a prefix such as `flows.onboarding/` says it.
- Failed and stuck runs in one filter: no call of the list shows both, so nobody could look before the call.
- One transaction for the page: a run is locked by its turn, and one run in trouble would undo the others.
- To delete many runs: a task of its own.
