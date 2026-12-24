# K04 — Macros for references, messages and state

Source: developer-experience review, 2026-12-24. This task needs a design first.

## Problem

The smallest actor is about 35 lines. Most of them are the same every time: a struct with `id`, an `ActorRef` impl
with `TYPE` and `Message`, and three derive lists with `#[serde(tag = "type")]` on the message enum.

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Counter { id: String }
impl ActorRef for Counter { const TYPE: &'static str = "counter"; type Message = CounterMsg; }
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CounterMsg { Add { amount: i64 } }
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct CounterState { total: i64 }
```

## Change

A crate `cicada-macros`, re-exported by the core behind a feature that is on by default. As a user writes it (the
design fixes the names):

```rust
#[cicada::actor_ref(type = "counter", message = CounterMsg)]
struct Counter { id: String }

#[cicada::message]
enum CounterMsg { Add { amount: i64 } }

#[cicada::state]
struct CounterState { total: i64 }
```

- What they expand to is what a user writes by hand today: the same serde form, the same schema, the same contract
  hash. A type written the old way and the same type written with the macros are one type to a node.
- A user's crate needs no `serde` or `schemars` line of its own for these: the expansion names them through the
  crate that re-exports the macros.
- Errors point at the user's code and say what to change.
- Writing it by hand stays supported and documented.

## Done when

- [ ] A test: the counter above, written both ways, has the same contract text and hash.
- [ ] A test crate that depends on the core alone, without `serde` and `schemars`, compiles an actor written with
      the macros.
- [ ] Compile-fail tests for the two most likely mistakes, with the messages they give.
- [ ] `docs/guide/core.md` leads with the macro form and keeps the long form in a section of its own. The README's
      first example uses it.
- [ ] The time of a clean `cargo build -p cicada` before and after is in your report.

## Check

```sh
cargo test -p cicada-macros
cargo test -p cicada --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A macro for the `Actor` impl itself.
