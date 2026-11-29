# Proposal

## Why

`CopyHeaders` (0.27.0) copies chosen headers, such as `work-id`, of a turn's message to every send of that turn. A
ready-made actor that answers a request in a later turn, triggered by another caller's message, then stamps that
other caller's work id on the answer. Factory saw it with the permit pool: a waiting session's grant is sent in the turn
of another session's `Release`, so the grant carries the releasing session's `work-id`, and the waiting session's next
sends carry the wrong one. Labels and payloads stay right. 0.27.0 fixed the same for the correlation id in the
scheduler and the container actor. Factory asked on 2026-11-29 (its stories 0009/12 and 0011/01).

## What Changes

- The permit pool, and each other ready-made actor that answers a request in a later turn, keeps the chosen headers
  of the request it answers: it stores them with the waiter and puts them on the message it sends itself before
  answering, so `CopyHeaders` carries them on to the answer and the answer keeps the requester's work id.

- **BREAKING:** the state contracts of `cicada.permits`, `cicada.placement` and `cicada.job-graph` change (design,
  decision 3), so this ships in a minor version, after 0.27.1 is released.

To decide in the design: which actors this covers (permit pool for sure; job graph, placement pool, rate limiter,
debouncer, batcher and topic each checked: who answers whom, in whose turn); which headers are kept (those of
`CopyHeaders`, all headers, or a list in each actor's settings); the stored state and contract change of each actor
(a new optional field, so old state still decodes); and the limits on what is stored.

## Out of scope

- Flows: a flow's sends already run in turns of its own messages.
- The core's `CopyHeaders` itself.

## Order

After `turn-span-headers`. Before `topic-delivery-retry`.

## Impact

Crates: cicada-actors, cicada.

`crates/cicada-actors/src/permits.rs` and the other actors the design names, their contracts and the files in
`docs/reference/contracts`. Docs handoff: the actors guide's part on work ids and `CopyHeaders`.
