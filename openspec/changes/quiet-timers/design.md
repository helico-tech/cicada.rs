# Design

The ready-made actors' own timers and heartbeats fill the outcomes: 76% of one Factory store. Each is sent with
`Retention::REMOVE_ON_DONE`, so one that ends `done` is not listed, and one that ends `failed` is, as today (owner's
N2, 2026-12-12). Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **Which messages.** The ones each actor sends itself, or a node sends, on a clock, many times for each thing an
   operator cares about:
   - the placement pool's `Check` (`placement.rs`, its arm), and each node's `Offer`, sent by the placement member
     task with `system.send_with` instead of `send`;
   - the scheduler's `Tick`;
   - the container actor's `Poll` (`cicada-containers`, `actor/mod.rs`);
   - the node-down monitor's `Poll`.

   Not a flow's `Continue`, the scheduler's `Run`, the debouncer's and batcher's `Flush`, the heartbeat watch's
   `Expire`, or the pool's `Notify`, `Alert` and `TellGone`: they come once per thing that happens, not per tick.

2. **What an operator loses** (review B1, B2, Q1 decided in the loop). A hidden outcome answers 404: `cicada get
   message <id>` and `cicada get caused <id>` say "not found" for it (`Store::status` is `None`; the minimal record
   only serves the dedup check). Each hidden message does cause something, so these causes answer 404: a scheduled
   `Run`'s `Tick`; a pool's `Alert` (`silent`, `back`, `conflict`, `full`) and a grant's `Notify`, from a `Check` or an
   `Offer`; a container's progress, end and flow reply, from a `Poll`; a `NodeDown`, from the monitor's `Poll`. What
   was caused stays listed; only the link up ends. Accepted, as the noise is what the owner chose to cut, and said
   plainly in the operations guide. Not taken: `Keep::last(n)`, which keeps n rows per actor (each container, each
   pool's `Offer`s and `Check`s together) and so leaves much of the noise.

3. **What a failed record shows.** Only a turn that fails is listed. Many problems end `done` and are hidden with
   it: a container runtime error or a container's `failed` end inside a `Poll`, a node-down read problem, a `Check`
   that marks a node silent; each is reported by what it causes (the container's end, the alert), which stays.

4. **Nothing else changes.** No setting, message, field or contract: the retention is an option of the send, not of
   the message type, so no type's version rises. Timers armed before the upgrade keep their old retention until they
   fire; `turn.cancel` ignores an id that is no longer pending.

5. **Tests**, one per message on `TestActors`: the armed timer in the actor's mailbox carries
   `Retention::REMOVE_ON_DONE`, and after it fires and ends `done` the outcomes of the actor's prefix do not list it.
   That a failed one is listed is the store's S10 rule, covered by the conformance suite.

## Breakage

- Nothing breaks. Handoff: the operations guide's note on outcomes names the hidden timers, the causes that answer 404
  (decision 2) and why `Run`, `Flush` and `Continue` stay.

## Design review

Round 1 (`quiet-timers.design.1`, not yet): B1 each hidden message causes something, said in decision 2; B2 a hidden
outcome answers 404 for a lookup and `caused`. Notes taken: what a failed record shows (decision 3), the tests check
the armed timer's retention, the requirements in the four actors' specs. Q1 decided in the loop: the 404 causes are
accepted and documented.
