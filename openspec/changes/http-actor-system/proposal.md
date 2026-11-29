# Proposal

## Why

The last piece of Factory's ask: `App::on_start` and `App::task` run in `worker --server`, so one `App` runs the same
start-up code on a store node and in an HTTP worker (ADR 0042 and 0064 refuse them there today).

## What Changes

- `cicada-client` implements the `ActorSystem` trait (`actor-system-trait`) over HTTP, for the calls the trait has.
- `worker --server` runs the app's start hooks and tasks with it, using the worker's scoped token
  (`server-token-scopes`).

To decide in the design: how `watch(WatchTarget::Every, …)` works over HTTP (the existing `/watches` routes and a
watcher actor hosted by the worker); errors and retries of each call; what a hook that needs a store-only call gets.

## Out of scope

- New HTTP routes beyond what the trait's calls need.

## Order

After `server-token-scopes`.

## Impact

Crates: cicada-client, cicada-app, cicada-sample-service, cicada-e2e.

`cicada-client`, `cicada-app`'s worker command, ADR 0042 and 0064 superseded in part by a new ADR; E2E: a worker over
HTTP runs a start hook that creates, sends and watches.
