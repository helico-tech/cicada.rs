# Proposal

## Why

`actor-labels` gives an actor labels, but a host can only read them one actor at a time. Factory wants every actor of
one finding or one repository, across types and levels, without cutting keys apart. The owner split this filter off
`actor-labels` on 2026-12-12 (S), to keep both changes small.

## What Changes

- The actor listings take one or more labels, all of which must match, next to the prefix:

  ```text
  $ cicada get actors --label repo=monorepo --label finding=fafe3eb5
  ADDRESS
  runs.agent/7k2m9xq4c1ab
  runs.fetch/7k2m9xq4c1ab
  runs.run/7k2m9xq4c1ab
  ```

  ```text
  GET /actors?prefix=runs.run/&label=repo=monorepo
  GET /actors/states?label=finding=fafe3eb5
  ```

- `ActorSystem` and the client take the filter on both listings.
- An appended migration adds the index the filter needs on PostgreSQL.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes; `design.md` holds the decisions.

## Out of scope

- Filters other than equality: not-equal, a set of values, a label that is present.
- Filtering the change feed, messages or outcomes by label.

## Order

After `actor-labels`. Before `actor-child-key`.

## Impact

Crates: cicada, cicada-axum, cicada-client, cicada-app.

A schema change (an appended migration), a new query parameter and response header, the CLI reference and the OpenAPI
document. The core, HTTP and app guides through the handoff.
