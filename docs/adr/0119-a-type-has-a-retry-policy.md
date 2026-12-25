# 0119. A type has a retry policy

Date: 2026-12-25

## Status

Accepted (task K03; the owner approved the change of G6 on this date). Amends G6,
[ADR 0038](0038-completing-leased-turns.md): the report of a failed turn may name the retry policy of the actor's type,
and [ADR 0023](0023-the-rules-of-a-watch.md): a notification follows the retry policy of the watcher's type. No database
schema changes, and of the contracts only that of `cicada.scheduler`.

## Context

A message was tried once unless its sender attached a retry policy. But the author of a handler knows whether it is safe
to run again, and had no place to say so. So every sender had to know it, and one that forgot lost the message at the
first failure of a mail server.

The runtime decides on a retry when a handler has failed. On a node the process that ran the handler decides. For a turn
leased over HTTP the server decides, and it need not host the type or know its code.

## Decision

- `Actor` has the provided method `fn retry() -> RetryPolicy`, the form of `Flow::retry()`. The default is
  `RetryPolicy::none()`: one run, as before. `defineActor` in TypeScript has the option `retry`.
- **G6 becomes:** the runtime never re-runs a handler that returned. It re-runs a handler that failed only when the
  message's own retry policy, or else its type's, asks for it.
- The message's own policy wins, also `RetryPolicy::none()`. A message without one follows the type: a send of a node, a
  turn or HTTP, a notification of a watch, and the copy of an operator's retry.
- The policy is the one of the code that ran the handler. It is not stored with the message and not registered.
- `TurnFailure` has the field `default_retry`, and the `failed` report of `POST /leases/complete` the optional field
  `defaultRetry`, a policy as in a send. A worker sends it with a retryable failure when the policy asks for more than
  one run. The server uses the message's policy, else this one, and ignores it for a failure that is not retryable.

## Consequences

- A new policy needs no higher version of the type, and holds at once for messages that already wait.
- Two nodes with different code can decide differently on one message: each failure is judged by the code that ran it.
- `retry` of a message stays what its sender attached: it is `null` for one that follows its type. `failures`,
  `lastError` and `deliverAt` show the retry. No list of types shows the policy.
- A worker that never sends the field stays correct, so the rules W1–W12, the fixtures and the referee do not change.
- An older server refuses a report with the field, and the worker gives the turn up until its lease runs out. So servers
  are upgraded before the workers of a type with a policy.
- "No policy" and "a policy of one run" are now two things. `Scheduler::ensure` sent the second for the first, so the
  scheduler's `Update` gets `clearRetry`, and its contract version 2. A `null` for `retry` keeps its meaning, no change,
  as every sender in Rust writes it for a field it does not give.
- Code that builds a `TurnFailure` names one more field, and the type is `PartialEq` without `Eq`.

## Not taken

- **In the contract.** It would count in the hash, so a new delay would need a higher version and a take-over.
- **In the contract, outside the hash.** Two nodes could disagree, and the last to start would win in silence.
- **Written on the message at its send.** The sender would have to read the registry, and a message that already waits
  would keep the old policy.
- **A policy from the host's settings** (`fn retry(&self)`). `Flow::retry()` has none either.
- **A policy per message type.** Out of scope; a sender can attach one to a message.
