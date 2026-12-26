# M11 — Find failures that are still open, and what ran where

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: actors.md, Migrations, and Messages and outcomes.

## Problem

The store knows that a failure was retried and the API does not say it, so a UI shows handled failures as open. An
outcome does not say which node ran it, nor when it began. It cannot be found by message type, correlation id, node or
error.

## Change

- Migrations: `outcomes.dismissed_at` with the partial index of open failures; `actors.claimed_at`, `outcomes.node`
  and `outcomes.started_at`; the indexes of the correlation id, hash indexes on PostgreSQL for the reason in the note.
- `retriedBy`, `dismissedAt`, `node` and `startedAt` in the views of outcomes and messages, and `startedAt` of a
  running turn.
- The filters `handled`, `until`, `correlationId`, `messageType`, `errorContains` and `node` of `GET /outcomes`;
  `messageType`, `correlationId` and `overdue` of `GET /messages`. A filter without an index looks at no more than
  10,000 rows per page.
- The client, the commands and the TypeScript methods take them.

Operations, as `openapi.json` of the design has them (`operationId`): `listOutcomes`, `listMessages`, `getMessage`,
`listCaused`, `getTurn`, `listTurns`.

## Done when

- [ ] Conformance cases on every store for each filter, with pages and both orders; a page that is short while `next`
      is set is one of them.
- [ ] The query plans on PostgreSQL and SQLite: open failures and the correlation id use their index.
- [ ] A test: a correlation id of 1000 characters of 4 bytes commits a turn on PostgreSQL.
- [ ] A test: an outcome made again under an old id has neither mark.
- [ ] The changelog and `docs/how-to/upgrading.md` say that the indexes are built while writes wait.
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

Dismissing and bulk retry: M12.
