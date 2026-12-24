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

- [ ] A test with two hosts of one type, v1 and v2: a message only v2 knows, and a state field with a default, each
      sent through the v1 host, behave as the design says.
- [ ] A test with a repeated message id across the two hosts.
- [ ] `docs/how-to/upgrading.md` says what happens during a rolling upgrade.

## Check

```sh
cargo test -p cicada --all-features
cargo test -p cicada-axum --all-features
```

## Out of scope

Automatic migrations, inferring whether two schemas are compatible, changing who may claim.
