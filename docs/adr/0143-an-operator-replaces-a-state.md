# 0143. An operator replaces a state

Date: 2026-12-27

## Status

Accepted (2026-12-27, task M16; the owner agreed on 2026-12-26). Extends [ADR 0015](0015-operator-actions.md) with an
action, and [ADR 0025](0025-the-claim-limit.md) with a second place that counts a lost claim. No guarantee and no table
changes.

## Context

Only a turn could write the state of an actor. When a state no longer decodes, no turn of that actor runs its handler,
so nothing in the system can repair it: every message ends `failed` with the cause `state`. The ways out were to delete
the actor, which also loses its mailbox, its children and its parent, or to change the row with SQL, past every check
and with no projection that hears of it.

## Decision

- **`PUT /actors/{type}/{key}/state` replaces the whole state** (`replaceActorState`, scope `operator`). The body is
  `state` and `expectedVersion`, both required, and the answer is the actor as it is then. In Rust it is
  `ActorSystem::replace_state` and `ActorClient::replace_state`, in TypeScript `cicada.replaceState`, on the command
  line `cicada replace state`.
- **The state is checked as that of a create**: over HTTP against the registered schema on every node, and by the decoder
  of a node that hosts the type. `422 invalid-state` otherwise.
- **A turn that runs is never overruled.** While an unexpired lease is held the answer is `409 turn-running`. The
  operator pauses the actor and waits.
- **`expectedVersion` is the version that the operator read.** With another one the answer is `409
  state-version-changed`, whose detail names the version of now. So a repair never undoes a turn that committed in
  between, and of two operators one is told.
- **It is one transaction under the lock of the actor's row.** It checks the lease, then the version, and writes the
  state and `version` + 1. The mailbox, children, parent, labels, pin, pause and `lastTurnAt` stay.
- **A lease that ran out is cleared in the same transaction, and its claim counts as lost.** The turn that held it may
  still run. With its lease cleared it can neither commit nor renew, so it cannot write over the repair. The next claim
  finds no lease that ran out and would count nothing, so the replace adds the 1 to `lostClaims`. A replace that is
  refused changes nothing, also not the lease.
- **It is a state change like that of a commit.** `GET /changes` and the projections see it.

## Consequences

- An actor is repaired with its mailbox and its children, and what failed since is retried in bulk.
- The schema does not know what a state means. The journal of a flow can match it and no longer fit the code or the
  messages under way; the [operations guide](../operations.md#repair-the-state-of-an-actor) warns of it.
- `version` counts the writes of a state, no longer only those of commits.
- An actor that was deleted and created again can have the version that was read before. The replace then writes to the
  new one. The version is no identity, and an operator who pauses the actor first sees it come back unpaused.
- `replace` is a built-in command. A host command of that name must be renamed.

## Not chosen

- Write at once and let the running turn fail on the version: the commit would need a check of the version, and the turn
  may already have called other systems.
- An optional `expectedVersion`: the call without it is the one that loses the work of a turn.
- A field on `PUT /actors/{type}/{key}`: that call leaves an actor that exists as it is, and a `worker` token reaches it.
- A patch of a state: it needs the operator to know the broken state as well, and more rules on the wire.
