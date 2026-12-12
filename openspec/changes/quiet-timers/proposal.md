# Proposal

## Why

The outcomes of a system that runs the ready-made actors are mostly their own timers and heartbeats. In one local
Factory store 4,014 of 5,313 outcomes (76%) were the placement pool's `Offer` and `Check`, the scheduler's `Tick` and
`Run`, and the container actor's `Poll`; the 55 outcomes of ten writes to Sigrid are lost between them. A message can
already hide its own record when it ends done (`Retention::REMOVE_ON_DONE`), but no ready-made actor uses it. The owner
chose to hide background messages on 2026-12-12 (N2).

## What Changes

- The ready-made actors and the container actor send their own timers and heartbeats with
  `Retention::REMOVE_ON_DONE`. One that fails stays visible, as today.

  ```text
  $ cicada get outcomes --prefix cicada.placement/       # today: 2,201 rows, 2,180 of them Offer and Check
  TYPE           ACTOR                      STATUS
  Release        cicada.placement/docker    done
  AskWithReply   cicada.placement/docker    done
  ```

- No new setting, message or field.

## To decide

- Which messages. My proposal: `Offer`, `Check`, `Tick`, `Run` and `Poll`. Not a flow's `Continue`: it stands between a
  message and what it caused, and a hidden record answers 404, so the chain of `cicada get caused` would break there.
- The same question for a scheduler's `Run`, which causes the message it delivers.
- Whether the minimal record that stays for the dedup window is enough for an operator who looks into a silent node.

## Out of scope

- The retention of the message a scheduler delivers, such as the poll of a host's own actor: it needs a field in the
  scheduler's state, which is a contract change. After `type-versions`.
- A mark or a filter for background messages.

## Order

After `actor-tree`.

## Impact

Crates: cicada-actors, cicada-containers.

No API, wire or contract change; a change in what listings show. The actors and containers guides through the handoff.
