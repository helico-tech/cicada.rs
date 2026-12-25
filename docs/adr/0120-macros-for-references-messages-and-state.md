# 0120. Macros for references, messages and state

Date: 2026-12-25

## Status

Accepted (2026-12-25, task K04). Replaces the decision "no proc macro" of
[ADR 0003](0003-actor-definition-api.md). No guarantee, wire format or contract changes.
Amended by [ADR 0123](0123-one-dependency-line.md): serde and schemars are public, at the root of the core.

## Context

Most of the smallest actor was the same in every program: the `ActorRef` impl, three lists of derives and
`#[serde(tag = "type")]`. A program also listed `serde` and `schemars` for it, in versions that fit those of Cicada. Two
mistakes compiled: a message `Add(i64)` failed at its first send, and a ref with two fields at the start of the node.

## Decision

- The crate `cicada-macros` holds three attributes, which `cicada` re-exports at its root: `actor_ref`, `message` and
  `state`. They write the long form. The long form stays supported, and both give the same contract text and hash.
- They add no rule that the user did not write, because a serde default or a schema limit changes the contract. `state`
  derives no `Default`, as many states have none.
- The expansion names serde and schemars as `::cicada::__private::..`, which is hidden and not for use by hand. A crate
  needs neither of its own.
- They refuse, at its place in the user's code, a shape that cannot work: a message of values without names, a ref of
  two fields or an enum without a conversion, a type name out of bounds, a tag of the user's own. A macro sees names and
  not types, so it refuses what a name tells; the start of the node still checks the rest.
- The feature `macros` is on by default. The other crates of the repository do not turn it on, so
  `default-features = false` on `cicada` leaves `cicada-macros` out of a program.

## Consequences

- `syn` stays in a build without the macros: serde's derive, `async-trait` and the macros of tokio use it.
- The attributes are not in the prelude, where `message` and `state` would be in the way of a user's own names.
- A crate that renames the dependency writes `extern crate its_name as cicada;` in its root.
- An attribute macro does not see a derive above it, so it comes first on the type.

## Not chosen

- One attribute over a module with the whole actor: it hides three plain types.
- `#[derive(ActorRef)]`: the crate would still need serde for the other derives.
- A `Default` in `state` with a way out: an error to look up, for one line saved.
