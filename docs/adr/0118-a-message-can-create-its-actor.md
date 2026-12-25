# 0118. A message can create its actor

Date: 2026-12-25

## Status

Accepted (task K01). Adds a field to the contract of [ADR 0100](0100-a-version-per-type.md) and to `PUT /types/{name}`
of [ADR 0036](0036-register-contracts-without-hosting.md), and changes what a send to an absent instance does, for the
types that ask for it. The texts of G1–G6 and S1–S10 stay as they are. No schema changes.

## Context

A message to an actor that does not exist is refused: `send` answers `NoSuchInstance`, and a turn that sends one fails
at its commit. So every caller creates first, although for most small actors the first state is just the default. The
sender is often another program than the host of the type: another node, a turn of another actor, a client over HTTP.

## Decision

- `Actor` has the provided method `fn create_on_send() -> Option<Self::State>`, `None` by default. With a state, the
  **first state** of the type, a message to an absent instance creates it with that state.
- The first state is part of the contract, as `createOnSend`, written only when there is one. The store keeps a contract
  as JSON already, so every sender reaches it. It counts in the hash, so two nodes cannot disagree on it; a type
  without it keeps its hash. A change of it is a changed contract and needs a higher version.
- The create and the message are one transaction. An enqueue creates after its check of a repeated id. In a commit such
  a send is an independent create, applied where creates are applied: after the deletes, before the pauses.
- The new instance has no parent, no pin and no labels. An explicit create gives those, or another state.
- A deleted or stopped actor starts a new life at the next message. An operator's retry is a message. A notification of
  a watch never creates.
- `PUT /types/{name}` takes `createOnSend` and `GET /types` shows it, so a worker over HTTP, in Rust or TypeScript,
  registers it with its schemas. The routes of sends and leases do not change.
- `NoSuchInstance` from `ActorSystem::send` is left as it is.

## Consequences

- One call is enough for an actor whose first state is always the same.
- A mistyped key creates an actor, where it was refused before. A node that hosts the type with the registered contract
  refuses an address its ref cannot read ([ADR 0121](0121-a-replaced-host-checks-like-a-node-without-the-type.md)).
- A type that ends itself and can still get late messages must not use it: such a message brings it back.
- A node of an older version refuses its own sends to an absent instance of such a type, and an older server refuses the
  field. Upgrade every node, then raise the version of the type.
- A send to an instance that exists costs nothing more. One that creates reads the type's row and inserts the actor.

## Not taken

- **A column of its own for the first state.** It needs a migration, and every reader of a contract a second value.
- **The first state outside the hash.** Two nodes could disagree, and the last to start would win in silence.
- **A constant `CREATE_ON_SEND` with `State::default()`.** It needs `Default` on every state.
- **A state given with the send.** Every sender would have to know it.
- **A mailbox without an actor until the first turn.** It has no row to lock and no due time.
