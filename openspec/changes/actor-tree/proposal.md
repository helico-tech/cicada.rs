# Proposal

## Why

To see what one piece of work is doing, an operator asks for an actor's children, then for the children of each child.
A Factory triage is four levels deep. With short keys (`actor-child-key`) the tree is also what makes a key readable.
The owner chose a tree view on 2026-12-12 (N2).

## What Changes

- A command prints an actor and everything under it, with the labels that differ from its parent's:

  ```text
  $ cicada get tree sigrid.repo/monorepo
  sigrid.repo/monorepo               workflow=sigrid repo=monorepo
  └─ sigrid.read/4hd81kzq0m3c
     ├─ runs.run/7k2m9xq4c1ab        finding=fafe3eb5
     │  ├─ runs.fetch/7k2m9xq4c1ab
     │  └─ runs.agent/7k2m9xq4c1ab
     └─ runs.run/b09x3tq8w5ne        finding=cf427366
  ```

- It walks `GET /actors/{type}/{key}/children`, which exists. The server does not change.

## To decide

- The limit on what it prints (my proposal: 500 actors, then a line that says it stopped).
- Whether `-o json` gives a nested or a flat list.
- Whether it also walks up, so that a run's address shows the work it belongs to.

## Findings to take

- From the code review of `actor-label-filter` (note 1): `Cli::check` builds its usage error from
  `Cli::command()`, so the usage line may name `cicada` instead of the host's binary; check and fix it here.

## Out of scope

- One route that gives a whole tree; only when the walk proves too slow.
- The terminal UI.

## Order

After `flow-runs-projection`. Before `quiet-timers`.

## Impact

Crates: cicada-app.

The CLI reference. The operations guide through the handoff.
