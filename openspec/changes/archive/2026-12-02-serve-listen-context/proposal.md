# Proposal

## Why

Factory's dashboard merges routes of its own through `App::http`: `/ui/` with static files and read-only `/factory/*`
with run outputs. The tokens file does not check routes a host merges (ADR 0087), and a browser page load cannot send
a bearer token. So Factory merges them only when `serve` listens on a loopback address. It cannot see that address:
the function of `App::http` gets only the router and the node, and `--listen` / `CICADA_LISTEN` are parsed inside
`cicada-app`. Factory should not copy that parsing (2026-12-02, Factory epic 0021; the owner said yes).

## What Changes

- `App::http_with(|router, system, ctx| …)`: like `App::http`, with an `HttpContext` that holds the address `serve`
  listens on and whether the token check of a tokens file is on. `App::http` stays as it is.

## Out of scope

- Per-request peer addresses (`ConnectInfo`): behind a local proxy every peer looks like loopback.
- A token check or sessions for routes a host merges.
- A context for a worker: `App::http` and `App::http_with` stay serve-only.

## Order

After `flow-over-http-e2e`. Before nothing.

## Impact

Crates: cicada-app.

A public method and type of `cicada-app`, additive; the app guide gets a paragraph through the handoff. No ADR: no
guarantee, wire format or schema changes.
