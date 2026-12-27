# T18 — The upgrade to 0.42.0, tried on a 0.41.0 project

Source: the work loop, 2026-12-27. 0.42.0 holds more than 30 tasks, and each wrote its own lines for the upgrade.

## Problem

`docs/how-to/upgrading.md`, Upgrade to 0.42.0, was written piece by piece. Nobody has followed it from start to end. A
first comparison with `CHANGELOG.md` found these missing or only in the changelog: `OpError::DeleteStopped`; what a host
adds that stores something under a container's name before the start; `LogEnd::read_from()`; the field `id` of
`ContainerSummary`; `flow_routes` in a `.routes(…)` of the host's own.

## Change

- Compare every entry of `CHANGELOG.md` for 0.42.0 that is marked breaking, or that says in which order to upgrade, with
  the section, and add what is missing. Check each against the code; an entry that is untrue is mended.
- Follow the section on the examples and the sample service of the tag `v0.41.0`, built against this version, and on a
  database that a 0.41.0 server wrote. What the section did not say is added.
- Put the section in the order in which a reader acts: before the first node, the order of nodes, workers and clients,
  what to do after the last node, then code changes. Headings, so that a reader finds a part.

## Done when

- [x] Every breaking entry of the changelog has its line in the section; the report lists the pairs.
- [x] `examples/` and `sample-service/` of `v0.41.0` compile and pass their tests against this version after only the
      changes that the section names; the report has the diff.
- [x] An SQLite and a PostgreSQL database of a 0.41.0 server, with a flow, a container job and a failed message in them,
      open in this version, and their actors go on.
- [x] The checks of the docs pass.

## Check

```sh
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

A change of behaviour: a bug found here becomes a task of its own. The release.
