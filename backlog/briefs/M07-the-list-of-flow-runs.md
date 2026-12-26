# M07 — The list of flow runs, with filters and counts

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: flows.md, points 1 and 2, GET /flows, /flows/stats and /flows/types.

## Problem

There is no list of runs under `/flows`. The projection `cicada.flow-runs` has only the flows that a host or
`CICADA_FLOWS` named, and filters on one type and one status. A UI also needs totals over the whole filter, not over a
page.

## Change

- `FlowRuns` finds every flow by its contract, as a unit struct. `of`, `flow`, `named`, `flow_named` and
  `CICADA_FLOWS` go, also from `images/server/compose.yml` and the guide. The stock server always has the list.
  `flow_routes` warns when the list is not declared.
- Version 2 of its row, with the fields of the note. A state that cannot be decoded gives a warning and no row, never
  an error: one such run must not keep the list from completing.
- `GET /flows`, `/flows/stats` and `/flows/types`. They read version 2 only and say `complete: false` until it is
  built. Leave the fields `paused`, `stuck`, `failures`, `lastError`, `nextTurnAt` and `turnRunning` and the parameter
  `stuck` to M08, with the store read `next_turns` that they need: they are in the document when they work. `labels`
  and `parent` are in the row already. `paused` does not go into the row, as a pause is no turn.
- `cicada.flows.list`, `.stats` and `.types`; `cicada get runs`. An ADR.
- Two findings of M06. The handler of a projection's rows in `crates/cicada-axum/src/handlers.rs` would answer 500 for
  `RowsError::VersionRemoved`: give it an answer of its own when a request can reach it. And on PostgreSQL a page of rows
  by parent reads every row of the projection (2.7 ms at 10,000 rows): measure it for this list, and test the plan.

Operations, as `openapi.json` of the design has them (`operationId`): `listFlowRuns`, `getFlowStats`, `listFlowTypes`.

## Done when

- [x] Tests over HTTP: runs of three flows, one of them registered by a TypeScript-like contract only, with each
      filter, the order, pages and counts.
- [x] A test: a store with one undecodable run and one actor that only looks like a flow completes version 2 and lists
      the others.
- [x] A test: while version 2 is built from a store with version 1, the answer is `complete: false`.
- [x] `docs/how-to/upgrading.md` shows the one line that replaces `FlowRuns::of`.
- [x] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [x] `docs/guide/actors.md` and `docs/guide/typescript.md` say it, with an example.

## Check

```sh
cargo check --workspace --all-targets
cargo test -p cicada-actors --all-features
cargo test -p cicada-examples --test flow_runs
cargo test -p cicada-axum -p cicada-client --all-features
cargo test -p cicada-app --all-features
CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui
CICADA_UPDATE_CLI=true cargo test -p cicada-server
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Steps, stuck runs and bulk calls: M08 and M09.
