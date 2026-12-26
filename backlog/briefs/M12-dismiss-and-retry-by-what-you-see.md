# M12 — Dismiss failures, and retry what the list shows

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: actors.md, bulk-retry and bulk-dismiss.

## Problem

A failure that nobody will retry stays in the list and in the counts for 7 days. A bulk retry by prefix also sends
every older failure under it, as it has no time window.

## Change

- `POST /messages/bulk-dismiss`: marks failures as seen. It deletes nothing, as the outcome also keeps the id from
  being used twice.
- `POST /messages/bulk-retry` takes the filters of `GET /outcomes`: `address`, `prefix`, `messageType`,
  `errorContains`, `since` and `until`. It leaves out what was retried or dismissed. The list with the same filters is
  the dry run.
- `bulk-cancel` keeps its body. The commands and the TypeScript methods follow.
- A failure that the dead letters sent again (`Redrive`) is not marked `retriedBy`, so it stays an open failure (found
  by M27, `crates/cicada-actors/src/dead_letters.rs`). Its redrive marks it, as every other retry does.

Operations, as `openapi.json` of the design has them (`operationId`): `bulkDismissMessages`, `bulkRetryMessages`,
`bulkCancelMessages`.

## Done when

- [ ] A test: the list with a filter, then a bulk retry with it, touches exactly those messages.
- [ ] A test: a dismissed failure is not retried by filter, and is retried by its id.
- [ ] Tests on every store of the new writes, a dismissal and a retry at the same moment among them.
- [ ] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [ ] `docs/operations.md` says it, with an example.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core
cargo test -p cicada-axum -p cicada-client --all-features
cargo test -p cicada-app --all-features
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Undoing a dismissal.
