# 0123. One dependency line

Date: 2026-12-25

## Status

Accepted (2026-12-25, task K05). Amends [ADR 0056](0056-shared-external-resource-crates.md) and
[ADR 0120](0120-macros-for-references-messages-and-state.md). No guarantee, wire format, contract or schema changes.

## Context

An application listed five or six crates of this repository, each with the same git URL and tag, and `serde` and
`schemars` in versions that fit. A store feature went on two of them. A tag changed on one line and not on another gave
two copies of the core, whose types do not fit together.

## Decision

- The core is the package `cicada-core`, in `crates/cicada-core`. `cicada`, in `crates/cicada`, is a crate without code
  of its own: it re-exports the core at its root and each other library crate a host uses as a module behind a feature:
  `app`, `actors`, `containers`, `agents`, `client`, `axum`, `otel` and `test`.
- A feature turns on what it needs, and a store feature reaches every part that is on. The routes of flow runs come with
  `actors` as soon as `app` or `axum` is on, as both build the HTTP API anyway. Only `macros` is on by default.
- The parts are modules with a glob of their crate, not renamed crates: the compiler then names `cicada::actors::Flow`,
  not `cicada::cicada_actors::Flow`.
- The core exports `serde` and `schemars` in public. The macros name them there. This replaces the hidden module
  `cicada::__private` of ADR 0120.
- The crates of the workspace depend on the core and not on `cicada`, which would hold them. They call it `cicada`, with
  `package = "cicada-core"`, so their code reads as a user's does. The core's own tests take `cicada` as a
  dev-dependency, as a package cannot depend on itself under another name.
- ADR 0056 keeps its rule that no library crate but `cicada-agents` depends on `cicada-containers`. `cicada` is the
  exception: it does so only when its user turns the feature on.
- A line per crate keeps working. Two programs of the workspace, `examples/one-line` and `examples/crate-per-line`, have
  only the lines of their layout; the gate builds each alone.

## Consequences

- The module paths of the core begin with `cicada_core`, and with them its log targets. The turn log names its target
  itself, `cicada::turns`, and keeps it. The other crates keep theirs, such as `cicada_actors::flow`: `cicada::actors`
  is a path in code, never a target.
- A `[patch]` of `cicada` alone does not reach the core.
- `crates/cicada/Cargo.toml` stays where it was. The consumer skill looks for it, so its older copies find new releases.
- A new library crate for hosts gets a feature and a module in `cicada`.

## Not chosen

- The library of `cicada-core` also named `cicada`: the log targets would stay, but `cargo doc --workspace` fails on two
  libraries of one name.
- One crate with everything in it: each user would compile it as one unit, and the checks of what a part may depend on
  would go.
- More features on by default: Docker and HTTP libraries in builds that did not ask for them.
- Exports of `tokio`, `axum` and `serde_json`: their versions and features are the program's own choice.
