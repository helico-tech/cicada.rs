# Docs handoff for type-versions

Version: 0.34.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A type has a version (ADR 0100). `Actor::VERSION` (1 to 2³¹−1, default 1) and `Actor::BASE_VERSION` (0 to 2³¹−1,
default 0: the version of what Cicada writes into a type, such as a flow's journal; a host leaves it at 0).
`Contract::version`, `Contract::base_version` and `Contract::versioned(version, base_version)`; `TypeDef`, `TypeView`
and `RegisterTypeRequest` carry both numbers. The contract's JSON form holds `"version"` only when it is not 1 and
`"baseVersion"` only when it is not 0, and the hash is taken over that form: every contract registered today keeps its
hash.

The registration rule, in the store's atomic step: an equal hash is registered already; another hash whose version and
base version are none lower and at least one higher replaces the registration
(`RegisterContractResult::Replaced { registered, previous }`); any other hash is a conflict whose reason names the rule:
`Type billing.invoice: version 2 is registered, this contract has 1`, `Type … : base version 1 is registered, this
contract has 0`, or `Type … is registered with a different contract at the same version: raise VERSION, or give the
type a new name`. `RegisterContractResult::Conflict` gains that `reason`. Of two concurrent replaces the higher numbers
end registered.

A node's start and a worker's start read the registry and check every hosted type before they register any: one
conflict fails the start and registers nothing. A replace is logged at info. A version out of bounds fails the start
(`StartProblem::Other`, naming the Rust type and `VERSION 0 is out of bounds: it is 1 to 2147483647`).

A claim, by a node or through `lease_turns`, admits an actor only when the claimer's contract hash for its type is the
registered one, checked in the claim's statement on every backend. `next_due_at` leaves such actors out. So after a
newer node replaced a type, an older node finishes the turn it runs (it commits), claims nothing more of the type,
does not spin, and goes on with its other types; a worker with the old hash gets `contractMismatch` and leases nothing
until it restarts with the new code.

HTTP: `PUT /types/{name}` takes optional `version` and `baseVersion` (absent: 1 and 0; 0 or above 2147483647: `400`).
A replace answers `200` with the new type; a conflict `409 contract-conflict` whose detail starts with the rule and
names both hashes. `GET /types` and `GET /types/{name}` always write `version` and `baseVersion`; a view of an older
server reads as 1 and 0. `ActorClient::register_type` sends the versions only when they are not 1 and 0, so a contract
at the defaults still registers on a 0.33 server; an older server refuses a body with them (`deny_unknown_fields`):
upgrade servers first. `cicada get types` has a `VERSION` column: `2`, or `2+1` with a base version.

Storage: migration 13 adds `actor_types.version integer NOT NULL DEFAULT 1` and `actor_types.base_version integer NOT
NULL DEFAULT 0` on SQLite and PostgreSQL. Additive: a node of schema 12 keeps running, registers and claims as before,
and cannot open the migrated database.

Proved by: the conformance module `crates/cicada/src/tests/conformance/type_versions.rs` (every backend: replace, the
three conflicts, concurrent replaces, a claim and `next_due_at` with an old hash); the runtime tests in
`crates/cicada/src/tests/runtime/type_versions.rs` (the rolling upgrade, one conflict stops a node's and a worker's
start, versions out of bounds); `a_newer_version_replaces_the_registration_and_names_the_previous_one` in
`crates/cicada/tests/registration.rs`; `a_database_of_schema_version_12_is_opened_and_its_types_are_at_version_1`
(SQLite and PostgreSQL); `a_newer_version_registered_over_http_replaces_the_type_and_an_older_one_is_a_409` in
`crates/cicada-axum/tests/api.rs`; `a_higher_version_is_sent_and_replaces_the_type_and_the_defaults_are_left_out` in
`crates/cicada-client/tests/client.rs`; `a_type_shows_its_version_and_its_base_version_when_it_has_one` in
`crates/cicada-app/src/output.rs`; the new cases of `fixtures/contracts.json`.

## 1. Architecture: the registration rule, S8, the claim's check, schema 13

**Where.** `docs/architecture.md`: the type registry section, the S8 row of the store guarantees, the part on
`lease_turns` (ADR 0037) and the schema version.
**Text.** The registry entry holds a version and a base version. The rule of registration as in What changed, atomic
in the store. S8: "… is eventually returned by `claim_due` to a claimer that keeps polling its type, holds the
registered contract of the type, and is eligible for it: any owner when it is not pinned, else the owner it is pinned
to (ADR 0052, ADR 0100)." `lease_turns` compares the hashes before the claim, and the claim checks the registered hash
again itself: the sentence that the check is not atomic with the claim goes (a claim already running when a replace
commits may still admit one round on PostgreSQL, as its statement snapshot started before). A start checks every
hosted type before it registers any. The schema is at version 13.
**Caveats.** Only a concurrent start in between can still leave part of a start registered; that start then fails with
the conflict, as before.

## 2. Guarantees: the S8 row

**Where.** `docs/guarantees.md`, the row of S8.
**Text.** Add the eligibility by the registered contract, and name the tests
`type_versions_a_claim_with_an_old_hash_admits_nothing_of_a_replaced_type` (conformance, every backend) and
`a_newer_node_takes_a_type_over_and_the_older_one_finishes_its_turn_and_goes_on_with_its_other_types`
(`crates/cicada/src/tests/runtime/type_versions.rs`).

## 3. Operations: changing a contract, and the schema line

**Where.** `docs/operations.md`, `Changing a contract`, and the line that names the schema version.
**Text.** A raised version is now the first strategy: change the type, raise `VERSION`, start nodes with the new code
(the first start replaces the registration; older nodes finish their running turn and claim nothing more of the
type), then restart or stop the old nodes. Messages of the type wait while no executor with the registered contract
runs. A new type name stays the way for a change the new code cannot read (and for a flow whose steps change order).
`cicada get types` shows the version. Schema version 13.
**Caveats.** Going back to a lower version after a higher one ran is refused at the start; it needs a backup. Workers
over HTTP whose type was replaced lease nothing until they restart with the new code.

## 4. Core guide: `VERSION`, the rolling upgrade, the promise

**Where.** `docs/guide/core.md`, near the contract and its hash (a new section, for example `Changing a type`).
**Text.** `const VERSION: u32 = 2;` on the `Actor` impl, with a state field that gained `#[serde(default)]`. Raising the
version is a promise of the author: the new code reads every state and message that older versions stored; Cicada does
not compare schemas. What a start does with a higher, a lower and an equal version (the table of the proposal), and
the reasons it prints. A Rust block can be taken from `InvoiceV2` in `crates/cicada/src/tests/runtime/type_versions.rs`:

```rust
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct InvoiceStateV2 {
    total: i64,
    #[serde(default)]
    due: Option<String>,
}

impl Actor for InvoiceV2 {
    type Ref = Invoice;
    type State = InvoiceStateV2;
    const VERSION: u32 = 2;
    // async fn handle(…)
}
```

`BASE_VERSION` is for Cicada's own types (flows); a host leaves it.
**Caveats.** A version is 1 to 2147483647. A version out of bounds fails the start.

## 5. HTTP guide: versions on `PUT /types` and in the views

**Where.** `docs/guide/http.md`, the registration of a type without a handler and the type view.
**Text.** As in What changed: optional `version` and `baseVersion` on `PUT /types/{name}`, `200` for a replace, `409`
with the rule, the view always has both; `ActorClient::register_type` leaves the defaults out.
**Caveats.** A server before 0.34.0 refuses a body with `version` or `baseVersion`: upgrade servers before clients that
send a raised version.

## 6. Upgrade guide: 0.34.0

**Where.** `docs/how-to/upgrading.md`, the 0.34.0 section.
**Text.** Every node runs 0.34 before any type raises its version: a 0.33 node does not check the registered hash in
its claims, so it would keep claiming a replaced type. Migration 13 is additive. Rust code that builds `TypeDef`,
`TypeView` or `RegisterTypeRequest` literals adds the versions; a match on `RegisterContractResult` adds `Replaced`
(and a pattern naming every field of `Conflict` adds `reason` or `..`).
**Caveats.** 0.34.0 must be released before `flow-keep` lands, which raises the flows' versions.

## 7. App guide: the `VERSION` column

**Where.** `docs/guide/app.md`, where `cicada get types` is shown, if it shows its columns.
**Text.** `NAME  VERSION  MESSAGES` (wide: `HASH`); the version is `2`, or `2+1` with a base version.
**Caveats.** None.

## 8. Caveats from the code review

**Where.** The upgrade guide's 0.34.0 entry, and the fixtures table of `docs/guide/http.md`.
**Text.** An actor pinned to a node (ADR 0052) whose type a newer version replaced waits until that node restarts with
the new code: its old node claims nothing of the type. The `contracts.json` row of the fixtures table: the cases hold
contracts with a version and a base version, whose numbers are part of the hash only when not 1 and 0.
**Caveats.** None.

## Blocking

None. `cargo test -p cicada-examples --doc`, `--test docs` and `--test skill` pass without prose changes.

## Status

Every check of the builder passed; see the change's report. All prose above is proposed text; nothing is written in a
protected file. `docs/reference/cli.md` did not change (the help of `get types` names no columns). `docs/openapi.json`
is regenerated in the change.
