# M01 — The TypeScript client has a method for every route

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: README.md of the design, The TypeScript client.

## Problem

The client of 0.41.0 has no method for 18 routes: `getStats`, `listNodes`, `getNode`, `listWorkers`, `listTurns`,
`getTurn`, `cancelTurn`, `purgeMailbox`, `listCaused`, `bulkCancelMessages`, `bulkRetryMessages`, removing a type,
`listProjections`, removing a projection, its schema, its changes, `listWatches` and removing a watch. A script or a
UI in TypeScript must call `fetch` itself for them.

## Change

- Add the methods in the style of `typescript/src/client.ts`: `null` for one absent thing, `boolean` for a change that
  may find nothing, `Listing` for pages. The methods of today keep their names.
- Group what is about one subject, as later tasks add more to each group: `cicada.nodes`, `cicada.workers`,
  `cicada.turns`, `cicada.projections`, `cicada.watches`. Everyday calls stay on `cicada` itself.
- The change stream of a projection uses the loop of `followChanges` in `src/events.ts`.
- A test compares the operations of `docs/openapi.json` with the client: a new route without a method, or a line in a
  short list of exceptions with the reason, fails it. The lease routes are such an exception, as the worker has them.

## Done when

- [ ] Each of the 18 routes has a method and a test on the fake `fetch`.
- [ ] The live test calls each group against the sample node.
- [ ] The test that compares the document with the client fails when a method is taken out.
- [ ] `docs/guide/typescript.md` says it, with an example.

## Check

```sh
bash scripts/ci/typescript.sh
```

## Out of scope

Any change of a route.
