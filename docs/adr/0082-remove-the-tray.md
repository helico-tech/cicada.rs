# 0082. Remove the tray

Date: 2026-11-28

## Status

Accepted for remove-tray. Supersedes [ADR 0074](0074-a-tray-crate-next-to-the-app.md). Completes
[ADR 0078](0078-remove-the-inspector.md): neither the inspector nor the tray stays.

## Context

ADR 0074 added `cicada-tray`, a menu bar worker for macOS, published in 0.25.0 and extended in the unreleased 0.26.0.
On 2026-11-28 the owner ruled the tray a design mistake: "No Tray, No Inspector". Cicada is a library with a command
line ([ADR 0011](0011-library-only.md), [ADR 0056](0056-shared-external-resource-crates.md)).

## Decision

- The repository holds no tray: `cicada-tray` and its example are removed before 0.26.0, with every `cicada-app` and
  `cicada` item that existed only for it (`on_worker_ready`, `WorkerReady`, `type_names`, `StopNow`,
  `Worker::end_grace`) and the config-file layer its Settings window added, with the reserved config name `tray.toml`.
- No GUI is left, so the change loop has no GUI rules (mockup boards, departures, manual GUI checks).
- Operators run `cicada worker` and look inside with `cicada` and its terminal UI.

## Consequences

- 0.26.0 publishes no `cicada-tray`; a project that uses it stays on 0.25.0 or drops it. A `cicada-app` host that used
  `on_worker_ready` or `type_names` (0.25.0) drops them.
- A future GUI needs a new decision; none is planned.
