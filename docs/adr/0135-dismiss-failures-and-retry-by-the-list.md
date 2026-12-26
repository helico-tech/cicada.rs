# 0135. Dismiss failures, and retry what the list shows

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M12). Amends [ADR 0015](0015-operator-actions.md): the filter of a bulk retry.
[ADR 0130](0130-find-open-failures-and-what-ran-where.md) made the marks and the filters that this uses, and
[ADR 0134](0134-a-retry-keeps-the-sender.md) left the mark of a redrive for later. No guarantee and no schema changes.

## Context

After an incident somebody lists the open failures by their error and their time, and wants to retry just those. The
bulk retry took a prefix and a type only. So it sent more than the list showed, or the caller sent the ids page by page.
Some failures need no retry: the customer is gone, or the work was done by hand. They stayed in the list, and the next
bulk retry sent them. It also sent a failure that the dead letters had redriven, so that message went out twice.

## Decision

- **`POST /messages/bulk-retry` takes the filters of `GET /outcomes`**: `address`, `prefix`, `messageType`,
  `errorContains`, `since` and `until`. They mean the same, and the same query of the store reads both. So the list with
  `status=failed&handled=false` is the dry run. A filter takes only open failures: those neither retried nor dismissed.
- **`POST /messages/bulk-dismiss` marks failures as seen.** It takes the same body and writes `outcomes.dismissed_at`.
  It deletes nothing: the outcome keeps the id of the message from being used twice (S10). By ids it also marks a
  failure that was retried. It counts what it marked; one that is unknown, did not fail or was dismissed before is skipped.
- **A retry by id does not look at the marks.** It sends a dismissed message too. So does the retry of a stuck flow run:
  whoever asks for that run to go on has seen it.
- **A redrive marks the failed message with `retriedBy`.** The commit that sends the copy writes the mark, for each send
  whose `retryOf` names a failed message that it repeats, by the check of ADR 0134. So a worker cannot mark any message.
- `bulk-cancel` keeps its body. It acts on pending messages, which have no error and no end.

## Consequences

- The Rust call takes `FailureSelection::Ids` or `FailureSelection::Matching(OutcomesQuery)`, so the value that lists is
  the value that retries. A query that asks for something else than open failures is refused, not ignored.
- A retry and a dismissal at the same moment can both win. The message is sent once and its outcome has both marks.
- A failure that comes between the list and the call is taken too. `until` with the time of the list leaves it out.
- `errorContains` and `messageType` have no index, so a call may read many outcomes. It reads the open failures only,
  through their own index.
- A redrive after the outcome is gone marks nothing, as before.
- A node before 0.42.0 refuses the new filters with `400`. Its own bulk retry sends dismissed messages again, and a
  commit through it marks no redrive. So dismiss after every node is upgraded.

## Not chosen

- `DELETE /outcomes/{id}`: a client that sends the id again would have its message run a second time.
- `POST /messages/{id}/dismiss`: it does the same as one id. The command line has `dismiss message ID`.
- A flag for a dry run: the list is one, and it shows the errors too.
- Undo of a dismissal: `handled=true` finds the message, and its id sends it.
- A field for any id in a report that the commit should mark: a worker could hide a failure that it did not send again.
