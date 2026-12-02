# Proposal

## Why

bollard logs Docker request bodies, `secret_env` of a container included, at `debug` under the target `bollard`. So
`RUST_LOG=debug` on a `cicada-app` node, or a host's own `debug` level, writes container secrets (Factory's OAuth
token) to the log. Today only the containers guide warns. Credentials must never reach a log line, also not through a
dependency (Factory, 2026-12-02; the owner chose C1, a hard cap).

## What Changes

- `cicada_app::log_filter(directives)`: the `EnvFilter` of the directives combined with a cap that never enables an
  event or span of the target `bollard` (or `bollard::…`) below `info`, whatever the directives say.
- `init_logging` (the logging of `App::run`) uses it, so `RUST_LOG=debug` is safe.

## Out of scope

- Redacting secrets inside bollard's lines; other dependencies that log bodies (none known).
- Filters of layers a host adds next to its own (each layer that writes needs the filter).

## Lane

Release: now

## Order

After `serve-survives-closed-stdout`. Before `flow-step-replaying`.

## Impact

Crates: cicada-app.

A public function of `cicada-app`; `App::run`'s logging; the containers guide's warning through the handoff.
