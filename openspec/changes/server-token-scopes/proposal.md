# Proposal

## Why

`cicada-app`'s server has no auth of its own (hosts add middleware through `App::http`), and an HTTP worker today
needs only the lease routes. With `http-actor-system`, a worker also creates, sends and watches, so a worker's token
must reach those routes but not, for example, the operator's delete routes (2026-11-29, Factory's VM workers outside
Azure, relayed on the owner's request).

## What Changes

- Bearer tokens with scopes for `serve`: for example `worker` (leases, create, send, watch) and `operator` (all).
  The server refuses a request whose token lacks the route's scope; the worker and the operator commands already send
  `--token` / `CICADA_TOKEN`.

To decide in the design: where tokens come from (a file, environment, hashed); the scope list and the route table;
constant-time comparison; what stays open (health); the interplay with a host's own middleware.

## Out of scope

- OAuth, mTLS and user accounts.

## Order

After `actor-system-trait`. Before `http-actor-system`.

## Impact

Crates: cicada, cicada-app, cicada-e2e.

`serve`'s router and settings, the CLI reference; an ADR (a security rule others follow); E2E with a worker token.
