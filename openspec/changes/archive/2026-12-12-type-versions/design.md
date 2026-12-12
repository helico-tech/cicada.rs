# Design

A type gets a version, 1 unless it says otherwise. A node with a higher version replaces the registered contract at
its start; from then on only executors with the registered contract claim the type's turns, so older nodes finish
their running turn and go on with their other types. A rolling upgrade replaces a stop of every node. It changes S8
(who is eligible for a claim) and a wire field, so an ADR:
[ADR 0100](../../../docs/adr/0100-a-version-per-type.md), which replaces the "Contract changes" row (strict
contract-hash equality) of the design questions in `docs/adr/README.md`. **BREAKING** (a public enum and struct gain a variant and fields),
0.34.0.

## Decisions

1. **Two numbers in the contract, in the hash only when not the default.** `Contract` gains `version` (≥ 1, from
   `Actor::VERSION`, default 1) and `base_version` (≥ 0, the version of what Cicada writes into a type, such as a
   flow's journal; 0 for an actor a host writes). Its JSON form adds `"version"` when it is not 1 and
   `"baseVersion"` when it is not 0, and the hash is taken over that form, as now. So every contract registered today
   keeps its hash, and a contract of version 2 has another hash than the same schemas at 1. `Contract::versioned(
   version, base_version)` sets them; `from_json` reads them, absent as 1 and 0. `Actor` gains `const BASE_VERSION:
   u32 = 0` beside `VERSION`; a host leaves it, and `cicada-actors` sets it for flows (`type-version-snapshots`).
   Bounds: a version is 1 to 2³¹−1 and a base version 0 to 2³¹−1 (a PostgreSQL `integer`); a type beyond them fails
   the start (`StartProblem::Other`), and `PUT /types` with one answers 400. Not taken: the version outside the
   hash (a worker's lease request names only hashes, so an old worker with unchanged schemas would keep leasing after
   a takeover); one number for a flow (a Cicada journal change would make every host raise its flows).

2. **The rule at registration, in the store's atomic step.** Equal hash: registered, unchanged (as now). No
   number lower and at least one higher: the new contract replaces the registered one
   (`RegisterResult::Replaced`, `RegisterContractResult::Replaced { previous }`). Otherwise a conflict that names the
   rule: a lower number (`billing.invoice: version 2 is registered, this node has 1`), the same numbers
   (`raise VERSION, or give the type a new name`), or one higher and one lower. A start that replaces logs it at info.
   `TypeDef` gains `version` and `base_version`. The replace is atomic against a concurrent one: under the row's lock
   or as an update conditional on the two numbers, so of two starts with versions 2 and 3 the registration ends at 3;
   the start of 2 conflicts when 3 came first, and otherwise succeeds and claims nothing of the type (review B3).

   **A start checks before it writes (review B2).** A node or worker registers its types one at a time, so a start in
   which type X replaces and type Y then conflicts would leave X replaced, its old nodes idle, and no node running it.
   So a start first reads the registry and applies the rule to every type; when any would conflict, the start fails
   and writes nothing. Only a concurrent start in between can still leave part of a start registered; the start then
   fails with the conflict as today, and the docs say so. Not taken: registering all types in one transaction (a new
   batch operation in the store and over HTTP for a race between two starts). Not taken: comparing the schemas for compatibility (out of scope);
   replacing only when no actor of the type exists (that is today's stop).

3. **A claim admits only the registered contract.** `claim_due` takes each type with the contract hash of the
   claimer, a map as `lease_turns` takes, and admits an actor only when its type's registered hash equals it, checked
   in the claim's statement on every backend, so a claim that starts after the replace commits admits nothing of the
   type for an older node; a claim already running may still admit one round (PostgreSQL's statement snapshot), and
   locking the type row in every claim is not worth that. A turn already running finishes and commits. `next_due_at`
   takes the same map and leaves out what the hash does not admit, so an older node with due messages of a replaced
   type sleeps instead of spinning, as for actors pinned elsewhere (review B1). A node keeps polling the type, so a
   restart with the new code resumes it.
   `lease_turns` passes its map through; its first answer, `contractMismatch` for the whole request, stays, and its
   rustdoc and the architecture no longer say the check is not atomic. Not taken: comparing versions in the claim
   (two more columns read per claim for what the hash already says); the node re-reading the registry before each
   poll (a window in which an old node claims after the replace).

4. **The wire.** `RegisterTypeRequest` (`PUT /types/{name}`) gains optional `version` and `baseVersion` (absent: 1
   and 0), which the client leaves out at their defaults, so it keeps working against a 0.33 server; an older server
   refuses them otherwise (`deny_unknown_fields`), so servers are upgraded first. A replace answers
   `200` with the new type, as an equal registration does; a conflict `409 contract-conflict` with the rule in its
   detail. `TypeView` (`GET /types`, `GET /types/{name}`) gains `version` and `baseVersion`, always written, and read
   as 1 and 0 from an older server. `cicada get types` shows a `VERSION` column (`2`, or `2+1` with a base version).
   `fixtures/contracts.json` gains cases with a version and a base version; existing cases keep their hashes.

5. **Storage.** Migration 13 adds `actor_types.version integer NOT NULL DEFAULT 1` and `actor_types.base_version
   integer NOT NULL DEFAULT 0` on both stores. Additive: a node of version 12 that keeps running registers and claims as before, and
   cannot open the migrated database.

6. **Upgrading to this release.** It needs no stop, but a running 0.33 node does not check the hash in its claims. So
   every node runs 0.34 before any type raises its version, and 0.34.0 is released before `flow-keep` lands, which
   raises the flows' versions (review Q1). Going back after a newer version ran is not possible
   without a backup: an older node is refused. Not taken: an operator command that forces a lower version (it would
   let old code read states it cannot read).

7. **Workers over HTTP.** No change in the rules: a worker whose type was replaced gets `contractMismatch` for its
   whole request and leases nothing until it restarts with the new code. A worker that registers with `PUT /types`
   at its start follows decision 2.

## Breakage

- Code: `RegisterResult` (crate-private) and `RegisterContractResult` gain a variant `Replaced`; `TypeDef`, `TypeView`
  and `RegisterTypeRequest` gain fields, so literals and exhaustive matches of them break: **BREAKING**, in the 0.34.0
  section. `Actor::VERSION` has a default, so actor impls compile unchanged.
- Doc blocks: none builds these types; the builder confirms with the `cicada-examples` doc, docs and skill tests.
- Crates: `cicada-conformance` builds `TypeView` literals and serves `PUT /types` in its referee server; it takes the
  versions too.
- Generated: `docs/openapi.json` (`TypeView`, `RegisterTypeRequest`), `docs/reference/cli.md` (`get types`).
  `fixtures/contracts.json` gains cases. Contract snapshots in `docs/reference/contracts` keep their hashes.
- Handoff: `docs/architecture.md` (the registration rule, S8, the lease check now in the claim, schema 13), the S8 row
  of `docs/guarantees.md`, "Changing a
  contract" and the schema line (13) in `docs/operations.md` (a raised version is the first strategy), the core guide
  (`VERSION`, a rolling upgrade, what raising promises), the HTTP guide (`version` on `PUT /types` and the view), the
  upgrade guide (0.34.0: every node on 0.34 before raising a version; migration 13).

## Design review

Round 1 (`type-versions.design.1`, not yet): B1 `next_due_at` filters by hash; B2 a start checks every type before it
writes; B3 the replace is atomic; B4 three stale requirements are modified (`A client registers a type over HTTP`,
`The typed client and OpenAPI describe registration`, the lease requirement's replacement scenario) and the next-due
requirement too; B5 bounds. Taken from the notes: the claim promise as written, `cicada-conformance` in the crates,
`Actor::BASE_VERSION`, `actor_types`, the S8 row, defaults left out by the client. Q1 decided in the loop: 0.34.0 is
released before `flow-keep` lands.
