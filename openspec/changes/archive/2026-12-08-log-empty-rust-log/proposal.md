# Proposal

## Why

The logging of `serve` and `worker` takes `RUST_LOG` when it is set and parses, else the host's directives of
`App::log_default`, else `info,sqlx=warn`. An empty `RUST_LOG=` parses: tracing-subscriber 0.3.23 makes a filter with
no directives and no default, so the node logs nothing at all, and the host's directives never apply. Blank
`CICADA_…` variables count as unset in `cicada-app`, and `EnvFilter::from_env_lossy` treats an empty variable as
missing. Factory found it on 0.32.0; the owner approved the fix on 2026-12-08 (L3).

## What Changes

- An empty or blank `RUST_LOG` counts as unset for the logging of `serve` and `worker`: the host's directives apply,
  else the default. This also holds for binaries without `log_default`, which now log at the default instead of not at
  all.

## Out of scope

- Other variables of tracing, and log formats.

## Order

After `command-exit-code`. Before `app-command-aliases`.

## Impact

Crates: cicada-app.

A fix of the start of `serve` and `worker`, for 0.32.1: a node started with an empty `RUST_LOG` now logs. The app guide
and operations through the handoff, if they mention it.
