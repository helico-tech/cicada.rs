# M18 — A container job made again does not show the old log

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: containers.md, What the stock server needs, point 0.

## Problem

The output store is keyed by the prefix and the key of a job, and nothing clears it. A job that is deleted and made
again under its key shows the log and the files of the old one. When the old log was cut at its cap, the new one is
never stored. This is so today for every host with a store, and with M22 it would be so on the stock server.

## Change

- When the container of a job is not there yet, `create()` removes what the store has under its name, before it makes
  the container. Not for a container that is adopted.
- An agent run writes `/cicada/run.json` under that key before its container exists, and its keys are random:
  `AgentContainer` turns this off.

## Done when

- [ ] A test that fails before the change: a job with a store ends, is deleted and made again under its key; only the
      new lines and files are there. Once with a log that was cut.
- [ ] A test: an adopted container keeps its stored log.
- [ ] The tests of `cicada-agents` pass; the record of a run stays.
- [ ] The advice in `docs/guide/containers.md` to remove stored outputs by hand is gone or right.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-agents
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Any route.
