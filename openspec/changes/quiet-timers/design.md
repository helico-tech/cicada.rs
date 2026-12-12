# Design

The ready-made actors' own timers and heartbeats fill the outcomes: 76% of one Factory store. Each is sent with
`Retention::REMOVE_ON_DONE`, so one that ends `done` leaves only the store's minimal record, and one that fails stays
in full, as today (owner's N2, 2026-12-12). Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **Which messages.** Those that only keep an actor's own clock or report that a node is alive, and cause nothing an
   operator follows:
   - the placement pool's `Check` (`placement.rs`, `arm_check`), and each node's `Offer`, sent by the placement
     member task with `system.send_with` instead of `send`;
   - the scheduler's `Tick`;
   - the container actor's `Poll` (`cicada-containers`, `actor/mod.rs`);
   - the node-down monitor's `Poll`.

   Not these, as each causes a message an operator may trace back with `cicada get caused`, and a removed record ends
   that chain: a flow's `Continue`; the scheduler's `Run`, which delivers the scheduled message; the debouncer's and
   batcher's `Flush`, which deliver what they held; the heartbeat watch's `Expire`, which reports a missed heartbeat;
   the pool's `Notify`, `Alert` and `TellGone`.

2. **Nothing else changes.** No setting, message, field or contract: the retention is an option of the send, not of
   the message type, so no type's version rises. Timers armed before the upgrade keep their old retention until they
   fire. What stays for each hidden one is the minimal record the store keeps for the dedup window (id, target, type,
   status, finish time, cause), so a lookup by id still answers within that time; a failed one is listed as today,
   which is what an operator looking into a silent node needs.

3. **Tests**, one per message on `TestActors`: after the timer fires and ends `done`, the outcomes listing of the
   actor's prefix does not hold it; a failing one (a probe or runtime that fails, where the actor lets the turn fail)
   is listed.

## Breakage

- Nothing breaks. Handoff: the operations guide's note on outcomes names the hidden timers and why `Run`, `Flush` and
  `Continue` stay.
