# Proposal

## Why

Factory (2026-12-02, v0.29.2): `factory serve --store p.db --listen 127.0.0.1:18092 2>err | head -1` stops the node.
`head` exits after the first log line, the write of `Listening on http://…` gets a broken pipe, and `serve` fails with
`cannot write to the output` (`node.rs`, after the bind and the start). The spec asks for that today ("The server fails
after the tasks started"). A node that loses its stdout (a log shipper that restarts, a closed terminal, `| head`)
should keep serving. Seen once by a Factory reviewer, not reproduced: a node in that state did not stop on SIGTERM.

## What Changes

- A failed write or flush of `Listening on` logs one warning and `serve` goes on serving; it no longer stops the
  node. The line stays the same when stdout works.
- A test: `serve` with a closed stdout answers requests and stops with exit code 0 on SIGTERM.


## Out of scope

- Where logs go (stdout or stderr) and tracing-subscriber's own "Unable to write an event" lines: the subscriber is
  the host's or `init_logging`'s, and drops lines on a broken pipe already.

## Lane

Release: now

## Order

After `serve-listen-context`. Before nothing.

## Impact

Crates: cicada-app, cicada-sample-service.

A behaviour of `serve` and its spec scenario; no API change.
