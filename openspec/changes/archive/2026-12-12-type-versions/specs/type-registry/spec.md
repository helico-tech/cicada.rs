## MODIFIED Requirements

### Requirement: A client registers a type over HTTP

PUT /types/{name} on the full router SHALL accept required state and messages fields, optional version and
baseVersion fields, and no other envelope fields. The server SHALL derive the type name from the path, compute the
hash and answer 200 with the stored TypeView for a new, equal or replacing registration. The read-only router SHALL NOT serve the write operation.

#### Scenario: A registration request

- **WHEN** a client puts an object containing the state schema and message-schema map to /types/counter
- **THEN** the response is 200 with name, hash, state and messages equal to the accepted stored TypeView
- **AND** an identical retry succeeds without changing the registration

#### Scenario: A malformed request

- **WHEN** the body is empty, malformed JSON, not an object, missing state or messages, or has non-object messages
- **THEN** the answer is 400 bad-request and nothing is registered

#### Scenario: Client-supplied identity fields

- **WHEN** the body includes name, type, hash or any other unknown envelope field, or a version below 1, a base
  version below 0, or either above 2147483647
- **THEN** the answer is 400 bad-request rather than ignoring or trusting the field
- **AND** unknown keywords within a schema document are preserved

#### Scenario: An invalid path or contract

- **WHEN** the path name is not a valid TypeName
- **THEN** the answer is 400 bad-request
- **WHEN** a parsed request has an invalid contract under the new registration rules
- **THEN** the answer is 422 invalid-contract and nothing is registered

#### Scenario: A wire conflict

- **WHEN** a client registers a different contract for an existing name that does not replace it by the version rule
- **THEN** the answer is 409 contract-conflict in the ordinary Problem shape
- **AND** its detail identifies the type, both hashes and the rule, while the existing registration stays unchanged

#### Scenario: Existing body and store errors

- **WHEN** a request exceeds the configured HTTP body limit
- **THEN** it receives 413 request-too-large without a registration
- **WHEN** a valid registration request reaches a closed store
- **THEN** it receives 503 store-unavailable

#### Scenario: Read-only mounting

- **WHEN** a client sends PUT /types/counter to actor_api_read
- **THEN** it receives the existing 405 method-not-allowed response and no registration occurs

#### Scenario: The registered schemas are used before a handler exists

- **WHEN** a contract is registered over HTTP on a system with no handlers
- **THEN** a create and send matching its usable schemas succeed and the message waits for a hosting worker
- **AND** a create or send that violates those usable schemas is refused by the existing schema gate

### Requirement: The typed client and OpenAPI describe registration

ActorClient::register_type SHALL send a Contract's state, messages and versions without a hash, leaving out versions at
their defaults, and return the stored TypeView.
It SHALL preserve ordinary problem errors on refusal. OpenAPI SHALL describe registerType with its request,
200 TypeView and problem responses only on the full router.

#### Scenario: Typed registration

- **WHEN** the client registers a generated Rust actor contract
- **THEN** the stored hash equals the locally generated hash and registration does not require a server handler
- **AND** a conflicting contract returns the client's normal Problem error without parsing its detail text
- **AND** a contract at version 1 and base version 0 sends a body without version fields, which a 0.33 server takes

#### Scenario: Generated API description

- **WHEN** the OpenAPI documents are generated
- **THEN** the full document includes PUT /types/{name} as registerType, the read document has no PUT on that path,
  and docs/openapi.json matches the generated full document

### Requirement: A host registers a contract without hosting its implementation

ActorSystem::register_contract SHALL accept a Contract without starting or hosting its actor. It SHALL compute the
hash from the name, the versions and the schemas, then use the store's atomic registration. An equal hash SHALL
return the stored contract. A different hash whose version and base version are none lower than the registered ones
and at least one higher SHALL replace the registration. Any other different hash SHALL return a conflict that names the rule, without
replacing it.

#### Scenario: Registration on a system without handlers

- **WHEN** a host registers a generated counter contract on an unstarted ActorSystem with no hosted types
- **THEN** registration succeeds, type reads show it, and no handler, actor, node row or actor-change hint is created
- **AND** hosted_types stays empty and queued counter messages are not executed by that system

#### Scenario: A hash supplied through a registry definition

- **WHEN** a Contract created with Contract::of carries a supplied hash that differs from its schemas' computed hash
- **AND** it is passed to register_contract
- **THEN** the operation stores and returns the computed hash, never the supplied hash

#### Scenario: An equal registration preserves the stored descriptions

- **WHEN** a second registration changes only schema descriptions
- **THEN** it succeeds with the first stored contract and hash, retaining the first descriptions

#### Scenario: A conflicting registration

- **WHEN** a registered type receives a contract with a different computed hash and the same versions, a lower
  version, or one number higher and the other lower
- **THEN** the result identifies the existing registration and requested hash and leaves the registration unchanged
- **AND** this holds whether or not an actor of the type exists

#### Scenario: A newer version replaces the registration

- **WHEN** a type registered at version 1 receives a contract at version 2 with other schemas
- **THEN** the registration holds the version-2 contract and hash, and the result names the previous one
- **AND** this holds whether or not an actor of the type exists

#### Scenario: A peer replaces descriptions after deletion

- **WHEN** one ActorSystem has cached description A, another deletes the unused registration and registers description B
- **AND** both contracts have the same description-insensitive hash
- **THEN** subsequent registration results and type reads through either system use stored description B
- **AND** neither Contract hash equality nor a stale local cache may substitute description A

#### Scenario: Concurrent first registrations

- **WHEN** clients concurrently register two different contracts for the same absent type
- **THEN** exactly one contract becomes registered and requests for the other return conflict
- **AND** concurrent registrations of an equal hash all succeed with the stored contract

#### Scenario: A local host starts later

- **WHEN** a node hosting the same type initializes after registration through the new operation
- **THEN** its equal generated contract succeeds, a higher version replaces the registration, and a lower version or
  the same version with another contract fails with the startup contract-conflict result that names the rule

## ADDED Requirements

### Requirement: A contract has a version and a base version

A contract SHALL have a `version` of at least 1, from `Actor::VERSION` with the default 1, and a `base_version` of at
least 0 for what Cicada writes into the type, 0 for an actor a host writes. Its JSON form SHALL hold `version` only
when it is not 1 and `baseVersion` only when it is not 0, and its hash SHALL be taken over that form.

#### Scenario: Existing hashes stay

- **WHEN** a contract of version 1 and base version 0 is hashed
- **THEN** its hash equals the hash of the same schemas before this change, and every existing contract fixture
  keeps its hash

#### Scenario: A new version has a new hash

- **WHEN** the same schemas are given version 2, or base version 1
- **THEN** the hash differs from version 1 and from each other, and `fixtures/contracts.json` holds such cases

### Requirement: A claim admits only the registered contract

A claim, by a node or through `lease_turns`, SHALL admit an actor only when the claimer's contract hash for its type
equals the registered hash, checked in the claim itself on every backend. A turn that is running when the
registration is replaced SHALL finish and commit.

#### Scenario: An older node stops claiming a replaced type

- **WHEN** node A runs version 1 of `billing.invoice` and node B starts with version 2
- **THEN** B's start replaces the registration, and A claims no new turn of `billing.invoice`
- **AND** A goes on with its other types, and a turn A was running commits
- **AND** B claims the waiting messages of `billing.invoice`

#### Scenario: An older node does not spin

- **WHEN** the only due messages of a node's hosted types belong to a type replaced by a newer version
- **THEN** that node's `next_due_at` answers nothing for them and it does not wake at once

#### Scenario: A worker with the old contract

- **WHEN** a worker leases with the version-1 hash after the version-2 registration
- **THEN** it gets `contractMismatch` and nothing is leased

### Requirement: A start checks every type before it registers

A node or worker start SHALL read the registry and apply the version rule to every type it hosts before it registers
any. When one would conflict, the start SHALL fail and register nothing. Two concurrent replaces SHALL end with the
higher numbers registered and the other start in conflict.

#### Scenario: One conflict stops the whole start

- **WHEN** a node hosts X at version 2 (registered at 1) and Y at version 1 with another contract than the registered
- **THEN** the start fails naming Y, and X stays registered at version 1

#### Scenario: Concurrent replaces

- **WHEN** two nodes start at once with versions 2 and 3 of a type registered at 1
- **THEN** the registration ends at version 3; the start of the node with version 2 fails with a conflict when 3
  registered first, and otherwise succeeds and then claims nothing of the type

#### Scenario: Versions out of bounds

- **WHEN** an actor declares `VERSION = 0`, or a version or base version above 2147483647
- **THEN** its node's start fails naming the type, and nothing is registered

### Requirement: Versions on the HTTP API

`PUT /types/{name}` SHALL take optional `version` and `baseVersion`, absent as 1 and 0, and answer 200 for a replace.
The type views SHALL always write `version` and `baseVersion`, and a view from an older server SHALL read as 1 and 0.

#### Scenario: Register a newer version over HTTP

- **WHEN** a client puts a contract with `"version": 2` for a type registered at 1
- **THEN** the answer is 200 with the version-2 type, and `GET /types/{name}` shows `version` 2
- **WHEN** it then puts the version-1 contract
- **THEN** the answer is `409 contract-conflict` with a detail that names the registered version
