# L01 — A node whose type was replaced checks inputs like a node without the type

Source: the open proposal `validation-after-type-replacement` of the old task list (found by the review of 0.40.1).
This task needs a design first.

## Problem

After a type is replaced by a newer contract, an old host can no longer claim that type, but it still checks
creates and sends with its own decoder. In the invoice test with a strict v1 decoder, v1 refuses a new optional
field that v2 accepts. It matters when both serve requests during a rolling upgrade.

## Change

Decide which decoder a host that was superseded may use. Prefer: when the local and the resolved hash differ, treat
the host like a node without the type for validation. Keep the registered schema checks over HTTP, and the decoder
checks on a host whose hash matches. Check the effect on raw creates, typed creates and address checks. If the
current rule stays, say in the upgrade guide that new inputs must be routed only to upgraded nodes.

## Done when

- [x] A test with two hosts of one type, v1 and v2: a message only v2 knows, and a state field with a default, each
      sent through the v1 host, behave as the design says.
- [x] A test with a repeated message id across the two hosts.
- [x] `docs/how-to/upgrading.md` says what happens during a rolling upgrade.

## Check

```sh
cargo test -p cicada --all-features
cargo test -p cicada-axum --all-features
```

## Out of scope

Automatic migrations, inferring whether two schemas are compatible, changing who may claim.

## Design

**The rule.** A node checks a create or a send with its own code only while its contract of the type is the registered
one. Once another contract has replaced it, the node checks like a node without the type. A lower contract that a `dev`
node registered over it counts too: the hashes are compared, not the versions.

**What a user sees.** Version 2 of the invoice adds the message `Void` and the state field `due`, with a default.
Node A still runs version 1, node B has started with version 2. A load balancer gives the requests to A:

```console
$ curl -X POST $A/actors/billing.invoice/7/messages -d '{"type": "Void", "payload": {}}'
before: 422 invalid-payload, "Unknown message type 'Void'"            now: 202; B runs it
$ curl -X PUT $A/actors/billing.invoice/8 -d '{"state": {"total": 1, "due": "2026-12-31"}}'
before, when version 1 has deny_unknown_fields: 422 invalid-state     now: 201, stored with `due`
```

The first case fails today for every type, strict or not. Nobody sets anything, and the order of a rolling upgrade
stays: start the new nodes, then stop the old ones.

**What each call checks on such a node.**

| Call | Still checked | No longer checked |
| --- | --- | --- |
| Send over HTTP | the registered message names and schema, the limits | the node's decoder |
| Create over HTTP | the registered state schema, the limits | the node's ref (the address) and decoder |
| `send_message`, `create_actor` (raw) | the registered message names, the limits | the same |
| `send`, `create` (typed) | the same as raw; the compiler checked the rest | the same |
| `turn.create_raw`, and every create at the end of a turn, on a node or a worker | that the type is registered | the same |

So a raw value from code that no decoder likes is accepted there and fails in its turn on the new node, as from a node
without the type today. Typed calls with the types of version 1 keep working: the raised version promises to read them.
Where the hash is the registered one, nothing changes.

**A repeated id.** It is answered before any check, on every node, as today. New is only that A can be the first: a
`Void` with id `x` through A is stored, `x` again through B is a repeat, and it runs once. Before, A refused it and a
client had to reach B by luck.

**In the code.** One function picks the checker, and its three users take it: `system.rs` (create, send), `turn.rs`
(raw create) and `executor.rs` (creates at the end of a turn). Each already reads the registration there, so no call
reads the store more often.

```rust
/// The hosted type that may check for `registered`: `None` when it is not hosted, or hosted with another contract.
fn checker<'a>(hosted: &'a HashMap<TypeName, HostedType>, registered: &RegisteredType) -> Option<&'a HostedType>
```

A replaced host also stops waking its own dispatch loop after a send, since it may not claim the message.
A type replaced between the check and the insert is not handled: the turn decides, as it does for every message.

**On the wire and in the store.** Nothing new: no field, no status, no migration. Some answers of an old node change
from `422` to `202` or `201`. ADR 0121 records the rule and amends 0026 and 0100. ADR 0114 names the old decoder as one
reason to refuse a replace of a hosted type; the other reason, a handler without turns, holds, so that rule stays.

**What breaks.** Code that counts on an old node to refuse raw JSON during a rolling upgrade: it gets an accepted
message that fails in its turn. No signature changes.

**Tests.** `tests/runtime/type_versions.rs`, two nodes on virtual time with a strict version 1: `Void` and `due` through
A run on B; a repeated id from A to B and from B to A; an address only version 2 takes; a raw create in a turn on A, and
on a worker; and the decoder still refuses on a host with the registered hash. `cicada-axum`: the same send and create
over HTTP, and a payload that version 2's schema refuses is `422` on both nodes.

**Docs.** `docs/how-to/upgrading.md` gets a part on what a rolling upgrade of a type does; also the core and HTTP
guides, operations, architecture, the rustdoc and the changelog. The problem texts in `openapi.json` say "hosting node"
and stay.

**Not taken.**

- Keep the rule and tell users to route new inputs to new nodes only: a load balancer cannot see a payload.
- Skip only a decoder that is strict, or try it and ignore its refusal: Cicada cannot tell a new field from a mistake.
- Compare versions instead of hashes: `dev` replaces a contract at the same or a lower version.
- Refuse every create and send of the type on the old node (`503`): the node can serve them, and clients would fail.
- Check raw values from code against the registered schema instead: the core has no validator (ADR 0026).
