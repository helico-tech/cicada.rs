# M27 — A retry keeps the sender of a message

Source: found by the reviewer of M08 on 2026-12-26, seen in a test.
Read first: `ActorSystem::send_copy` in `crates/cicada-core/src/runtime/system.rs`; `expects_reply` and the check of
the caller in `crates/cicada-actors/src/flow.rs`, and their counterparts in `typescript/src/flow/`.

## Problem

A retry sends a copy of a finished message without its `from`. An actor that looks at the sender does not know the copy:

- A flow takes a `Reply` only from the target of its request. When a `Reply` failed for good, its retry ends `done`, the
  flow ignored it and waits for ever, and the failure is gone from the open failures. Nobody sees that anything is
  wrong.
- A run takes some messages only from the flow that started it, by the same comparison.

This holds for `POST /messages/{id}/retry`, `bulk-retry`, `cicada retry` and the retry of a flow run.

## Change

- The copy has the `from` of the original, on every path of a retry and on all stores. Check what else reads `from` and
  would now behave differently: watches, `causedBy`, the dead letters and their redrive, the reply route, the ready-made
  actors, tracing. The copy still names the original in `causedBy`.
- Only the core sets a sender on a retry. No route and no client may choose it: a message sent over HTTP has none, as
  before.
- The guide and ADR 0133 lose the sentence that M08 wrote about a failed `Reply`; `docs/architecture.md` says what a
  copy keeps.

If a copy with a sender breaks a rule of the store or a guarantee (G1 to G6, S1 to S10), stop and report it.

## Done when

- [x] A test: a parent waits for a child, the `Reply` fails for good, its retry ends the parent; by one id, by
      `bulk-retry` and by the redrive of the dead letters, and for a parent in TypeScript.
- [x] A conformance case: the copy has the sender, the correlation id, the headers and the policies of the original, on
      every store.
- [x] A test: a message sent over HTTP cannot name a sender, also not through a retry.
- [x] The docs say what a copy keeps.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core --all-features
cargo test -p cicada-actors --all-features
cargo test -p cicada-axum -p cicada-client --all-features
cargo test -p cicada-examples --test docs --test skill
(cd typescript && npm run check && npm test)
```

## Out of scope

Marking failures as seen, and new filters of `bulk-retry`: M12.
