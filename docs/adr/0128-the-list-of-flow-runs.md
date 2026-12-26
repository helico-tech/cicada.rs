# 0128. The list of flow runs

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M07). Builds on [ADR 0122](0122-routes-for-flow-runs.md) and
[ADR 0124](0124-projections-find-their-types-by-contract.md). Version 2 of the projection `cicada.flow-runs` of
[ADR 0102](0102-projections-rows-an-app-shapes.md). No guarantee changes.

## Context

There was no list of runs under `/flows`. The projection `cicada.flow-runs` had only the flows that a host, or
`CICADA_FLOWS` of the stock server, named: a flow that nobody named was missing without a word. A reader could filter on
one type and one status, and had to count the runs itself, page by page.

## Decision

- **`FlowRuns` finds the flows itself**, by their registered contracts: a type is a flow when it takes `Continue` and
  its state has an `input` and a `journal`. The routes of one run use the same test. `FlowRuns` is a unit struct, and
  the ways to name a flow are gone, `CICADA_FLOWS` too. The stock server always declares it.
- **Three routes, next to those of one run.** `GET /flows` gives the runs newest first by their start, with filters on
  type, status, prefix, label, parent, start and end. `GET /flows/stats` counts the runs per flow and status over the
  whole filter. `GET /flows/types` gives each flow with the JSON Schema of its input. The first two take a `read` token;
  the types take a `worker` token too, as `GET /types` does.
- **One view for a run in both places.** `FlowRunView` gains `type`, `key`, `labels` and `parent`. In a list `output`
  is left out, as it can be large and is in the run itself.
- **Version 2 of the row** adds `phase` (`active` or `ended`), `armed`, `retries`, `tries` and `notRetryable`. `phase` is
  a filter, as is every status.
- **The routes read version 2 only**, complete or not, and say `complete: false` until it is built. The rows of version 1
  lack the new fields, and a page of them would look right and be wrong.
- **A state that does not decode gives a warning in the log and no row.** An error would keep the version from
  completing: one odd actor would hold up the list for everybody.
- **A node that is left behind says so.** When a newer version of the list has completed, this node's is gone. The
  answer is `409 projection-version-removed`, and not `projection-version-changed`: reading again does not help.
- **`flow_routes` logs a warning** when the host does not declare the list, and the two routes then answer
  `404 no-such-projection` with the line to add. The other routes work without it.

## Consequences

- After an upgrade the list is built once from every run. Until then `GET /flows` can miss runs.
- `VERSION` of the projection rises with the version of the flow engine too. Otherwise nodes of two releases would write
  one version, and the older one would take the row away from a run that it cannot decode. A test holds the pair of
  numbers.
- `endedSince` has no index: a page looks through at most 1000 ended runs. So a page can be short, or empty, while
  `next` is not null.
- The counts read each row they count. More than 1000 groups of a flow and a status are refused with a `400`: narrow
  the count by `type` or `prefix`.
- A run that goes on writes its row at each turn, as `armed` changes.
- A page by `parent` on PostgreSQL reads only the children when they are few. For a parent with many, the planner reads
  the rows of the projection in order: 1.8 ms for 500 of 10,000 runs.

## Not chosen

- A list of names next to the contracts: two ways to say the same, and a name that is forgotten is the old fault.
- `paused` in the row: a pause is no turn, so it does not write a row.
- Rows of version 1 while version 2 is built: see above.
- `type`, `status` and the rest through `GET /projections/cicada.flow-runs`: its filters take one value each, and a
  client would have to know the row.
