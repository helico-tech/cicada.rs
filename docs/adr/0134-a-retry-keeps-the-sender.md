# 0134. A retry keeps the sender of a message

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M27). Amends [ADR 0015](0015-operator-actions.md), which sent the copy without a sender,
[ADR 0028](0028-the-ready-made-actors.md), whose redrive came from the dead letters, and
[ADR 0038](0038-completing-leased-turns.md) and [ADR 0040](0040-remote-turns-over-http.md): a send in a report may name
the failed message it repeats. No guarantee, stored format or schema changes.

## Context

A retry sent a copy of a failed message without its `from`. An actor that looks at the sender did not know the copy. A
flow takes a `Reply` only from the target of its request. So the retry of a `Reply` that had failed ended `done`, the
flow ignored it and waited for ever, and the failure was gone from the open failures. The redrive of the dead letters
had the same end: its copy came from the dead letters. The ready-made actors ignored or refused the copy of a message to
themselves in the same way, such as a topic's `Deliver`.

## Decision

- **The copy has the sender of the original**, or none when the original had none. This holds for every retry: by id, in
  bulk, of a flow run, and the redrive of a letter. The other fields of a retry stay as in ADR 0015, and its `causedBy`
  names the original. A redrive still keeps the type, the payload and the correlation id only, and is caused by the
  `Redrive`.
- **Only the core sets a sender.** It reads it from the stored outcome of the original. No request has a field for one.
- **A redrive names the failed message, not the sender.** The dead letters can run in a worker over HTTP, and a sender
  in the report of a worker would let it write any. So a send in a report may have `retryOf`, the id of a failed
  message. The serving system reads that message before the commit. When it ended `failed` and has the same target, type
  and payload as the send, the new message gets its sender. Otherwise the sender is the leased actor, as for every send.
  A finished message does not change, so the read need not be part of the commit. A read that fails commits nothing.
- **An old `Escalate` of a supervisor does nothing once its child is no longer given up.** The copy now comes from the
  supervisor itself, and it would restart a healthy supervisor from above.

## Consequences

- A retried `Reply` ends the wait of its flow. A run also takes the copy of a `Cancel` or a `Retry` from the flow that
  started it as one from that flow.
- **A copy can be outdated.** A child fails, its reply fails at the parent, somebody retries the child and then sends the
  reply again: it fails the parent, while the child goes on. The run cannot see that the reply is old. Without a sender
  it ignored the copy. Another retry of the parent takes the new end of the child. The guide gives the safe order: the
  reply first, then a retry of the parent.
- **A redriven message lost its headers**, and a `CopyHeaders` observer gives it those of the `Redrive`. A job graph
  sees that on a redriven `Report` or `SendCancel`, and puts the stored headers of its `Start` on what it sends for it.
  The pools do not: an answer to an actor for a redriven `Notify`, and every answer for a redriven `TellGone`, gets the
  copied headers of the `Redrive`. For a `TellGone` the pool cannot know the old ones, as the holder is out of its
  books. A retry by id keeps the headers.
- An actor that trusts its sender now acts on a copy too. Such a message failed or was cancelled, so its effects were
  not applied; but its handler may have run, and somebody may have done the work since. That is so for every retry.
- A timer of a ready-made actor stays without effect when it is retried: these actors compare the id of the armed timer.
  A retried `Check` of a placement pool therefore ends `done`, where it was refused before.
- A letter can outlive the outcome of its message, which is kept 7 days by default. The redrive then comes from the dead
  letters, and a flow ignores a `Reply` from them.
- `retryOf` gives a worker nothing that it does not have: it can lease the turn of any actor and send as that actor.
- A node before 0.42.0 refuses a report with `retryOf`. A worker that hosts the dead letters is upgraded after the
  nodes.
- Each distinct message that a report names in `retryOf` costs one read.

## Not chosen

- The sender in the report: a worker could name any.
- The sender from the letter: it is in the state of an actor, which a client may write when it creates the actor.
- A redrive that marks the outcome of the failed message with `retriedBy`: it needs a change of the commit in every
  store. The failure stays among the open failures, as before.
  [ADR 0135](0135-dismiss-failures-and-retry-by-the-list.md) adds it.
- `retryOf` for hosts: an own actor that sends failed messages again has not been asked for.
