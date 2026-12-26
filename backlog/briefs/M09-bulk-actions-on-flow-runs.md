# M09 — Cancel or retry many flow runs in one call

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: flows.md, the bulk routes.

## Problem

After a bug that failed 200 runs each needs its own `POST …/retry`.

## Change

- `POST /flows/bulk-cancel` and `/bulk-retry`, by addresses or by the filter of the note, at most 1000 per call.
- A repeat of the call is safe by the ids of its messages. When the message with that id has itself failed, was
  cancelled or purged, the call sends again with the id of that outcome in the hash.
- The call pages on until 1000 messages were sent or no row is left; `more` is true only when one more run could be
  acted on.
- `cicada retry runs`, `cicada cancel runs`, and `cicada.flows.retry` and `.cancel`.

Operations, as `openapi.json` of the design has them (`operationId`): `bulkCancelFlowRuns`, `bulkRetryFlowRuns`.

## Done when

- [ ] A test: 1500 failed runs, of which the newest 1200 cannot be retried; repeated calls reach the other 300 and
      end.
- [ ] A test: a failed run whose `input` no longer fits the flow's own Rust type, while its state still reads as a
      flow's, gets a `Retry` and that turn fails; the state is repaired in the store, and a second bulk retry sends
      again and moves the run. A run whose state is no flow's at all is skipped.
- [ ] A test: two calls in a row send each run one message.
- [ ] `{}`, `stuck` alone and both forms together are a 400.
- [ ] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [ ] `docs/operations.md` says it, with an example.

## Check

```sh
cargo test -p cicada-actors --all-features
cargo test -p cicada-app --all-features
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Bulk delete of runs: M17 deletes actors by address.
