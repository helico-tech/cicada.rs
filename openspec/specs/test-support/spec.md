# test-support Specification

## Purpose
TBD - created by archiving change test-probe. Update Purpose after archive.

## Requirements

### Requirement: A probe stands in for an actor type and records what it receives

`cicada-test` SHALL have `Probe<R>`, an actor for any `ActorRef` `R` that a test hosts in place of the real type.
It SHALL accept any initial state and never write it. `received()` SHALL return one entry per message that reached
it, in order of first arrival, with the message decoded as `R::Message`, its sender, the instance and its
correlation id. Clones of a probe SHALL share one record.

#### Scenario: Messages from two senders

- **WHEN** a probe instance created with `NoState` receives a message from actor `a`, then one from outside an actor
- **THEN** `received()` returns both, decoded, in that order, with sender `a` and then no sender

#### Scenario: A message handled twice

- **WHEN** a message sent with a retry policy of 2 attempts reaches the probe twice, because its first turn failed
- **THEN** `received()` holds it once

#### Scenario: A probe without a reply

- **WHEN** a probe made with `Probe::new()` receives a message
- **THEN** it records the message and sends nothing

### Requirement: A probe answers with a reply chosen by a closure

`Probe::replying` SHALL take a closure that maps each received message to no reply or one `ProbeReply`. A reply SHALL
go to the message's sender (`to_sender`) or to a given address (`to`), carry the request's correlation id unless one
is set, and be committed with the probe's turn. A reply that cannot be sent SHALL fail the turn with an error naming
the cause.

#### Scenario: A reply to the sender

- **WHEN** a cart sends a quote request with correlation id `c1` to a pricing probe that answers with a quote
- **THEN** the cart receives the quote with correlation id `c1`

#### Scenario: A reply to an address taken from the message

- **WHEN** a request carries an actor route with address `b` and correlation `r7`, and the closure answers to that
  address with that correlation id
- **THEN** `b` receives the reply with correlation id `r7`

#### Scenario: A reply to a sender that is missing

- **WHEN** a message from outside an actor reaches a probe whose closure answers with `to_sender`
- **THEN** the turn fails with an error that says the message has no sender, and the message stays recorded

#### Scenario: A reply that does not encode or names a refused address

- **WHEN** a probe's closure answers with a value that does not encode, or with `to` an address the registry refuses
- **THEN** the turn fails with an error naming the cause, and the message stays recorded

### Requirement: A test node can register a type it does not host

`TestActorsBuilder::register::<A>()` SHALL register the contract of `A` on the test node without hosting `A`.

#### Scenario: Create without hosting

- **WHEN** a test registers `A` and creates an `A`
- **THEN** the create succeeds, and no turn of `A` runs on the test node

#### Scenario: A conflicting contract

- **WHEN** a test registers `A` on a store that holds another contract of the name of `A`
- **THEN** `build` fails with a `StartError` that names the type

### Requirement: A contract snapshot asks for a raised version

`cicada_test::check_contracts` and `assert_contracts_match` SHALL compare a contract whose hash differs from its
snapshot by version and base version, through the public `cicada_test::version_problem(old, new)`. A raise (none
lower, at least one higher) SHALL be recorded only in update mode; any other change SHALL fail, also in update mode.
The ready-made references and the container job fixtures SHALL follow the same rule.

#### Scenario: A changed contract with the same version

- **WHEN** a type's state gains a field and its `VERSION` stays 1
- **THEN** the check fails with a sentence that says to raise `VERSION` to 2 or give the type a new name
- **AND** with `CICADA_UPDATE_CONTRACTS=true` it fails the same way and writes nothing

#### Scenario: A raised version

- **WHEN** the same change comes with `VERSION = 2`
- **THEN** the check fails without update mode and names version 2, and with update mode records the snapshot

#### Scenario: A lower version

- **WHEN** a snapshot records version 2 and the type now declares 1
- **THEN** the check fails, also in update mode

#### Scenario: One number higher and one lower

- **WHEN** a snapshot records version 1 and base version 1, and the contract now has version 2 and base version 0
- **THEN** the check fails, also in update mode, naming both pairs

#### Scenario: A ready-made reference changed at the same version

- **WHEN** a ready-made actor's contract changes and its version stays, and the reference check runs with update
- **THEN** it fails with the same sentence and leaves the file in `docs/reference/contracts` as it was

### Requirement: Flows and container jobs have a version and Cicada's base version

`Flow` and `ContainerJob` SHALL have `const VERSION: u32 = 1`, used as the type's version. Every flow type SHALL have
`cicada_actors::flow::FLOW_VERSION`, and every container job type `cicada_containers::CONTAINER_VERSION`, both 0 in
this release, as its base version.

#### Scenario: Hashes stay

- **WHEN** a flow or a container job without a `VERSION` is registered
- **THEN** its contract hash equals the hash of the same type in the previous release

#### Scenario: A host raises a flow's version

- **WHEN** a flow declares `VERSION = 2`
- **THEN** its contract has version 2 and base version 0
