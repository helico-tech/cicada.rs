# M08 — One flow run: its steps, and why it does not go on

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: flows.md, points 3 and 4, the routes of one run, and Decisions 3 to 7.

## Problem

A run whose turn failed for good still says `running`, and nothing in `/flows` says why. `POST …/retry` answers 409
for it. What a run did is only in the raw journal of its state, which needs an operator's token and knowledge of its
form.

## Change

- The store read `next_turns` as the note gives it, for a page of runs in a fixed number of statements.
- `stuck`, by the rule of the note, the look at the mailbox included. `failures`, `lastError`, `nextTurnAt`,
  `turnRunning` and `paused`, on one run and in the list, and the parameter `stuck` of the list. `labels` and `parent`
  on one run too.
- `include=input,steps,results`: the steps in a form of their own.
- `retry` moves a stuck run on. It goes through the core's retry of the failed message, so that its outcome is marked.
- `labels` at the start. The commands and the client follow: `cicada get run` shows the steps and why a run is stuck.
- An ADR that amends 0122: a `worker` token may read the input, the steps and their results of a run whose key it
  knows, as it can lease the turn with the whole state; and `retry` also moves a stuck run.

Operations, as `openapi.json` of the design has them (`operationId`): `getFlowRun`, `startFlowRun`, `retryFlowRun`,
`signalFlowRun`, `cancelFlowRun`.

## Done when

- [ ] Tests: a run that is stuck because of a failed turn, a purged message, a start that was cut off; and one that is
      not: between two turns, in a wait, retried while its mailbox is paused.
- [ ] A test: retry of a stuck run moves it on and marks the outcome `retriedBy` in the store.
- [ ] The steps of a run with every kind of step, a cleanup and a failed step, from Rust and from TypeScript.
- [ ] A test: a page of 100 runs needs the same number of statements as a page of 1.
- [ ] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [ ] `docs/guide/actors.md` says it, with an example.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core
cargo test -p cicada-actors --all-features
cargo test -p cicada-app --all-features
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Attempts and duration of each step: held, step 9 of the design.
