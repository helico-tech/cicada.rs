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

- [x] A test: the counter above, written both ways, has the same contract text and hash.
- [x] A test crate that depends on the core alone, without `serde` and `schemars`, compiles an actor written with
      the macros.
- [x] Compile-fail tests for the two most likely mistakes, with the messages they give.
- [x] `docs/guide/core.md` leads with the macro form and keeps the long form in a section of its own. The README's
      first example uses it.
- [x] The time of a clean `cargo build -p cicada` before and after is in your report.

## Check

```sh
cargo test -p cicada-macros
cargo test -p cicada --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A macro for the `Actor` impl itself.

## Design

**What a user writes.** A prototype of this compiled in a crate with `cicada` as its only dependency.

```rust
use cicada::prelude::*;

#[cicada::actor_ref(type = "counter", message = CounterMsg)]
pub struct Counter { pub id: String }

#[cicada::message]
pub enum CounterMsg { Add { amount: i64 }, Import(Import) }

#[cicada::state]
#[derive(Default)]
pub struct CounterState { #[serde(default)] pub total: i64 }

#[cicada::state] // also for a type inside a message or a state
pub struct Import { pub file: String }

#[cicada::actor_ref(type = "maintenance.cleanup", message = CleanupMsg)]
pub struct Cleanup; // a singleton
```

**What each adds.** Nothing else: a rule the user did not write would change the contract.

| Macro | Derives | And |
| --- | --- | --- |
| `actor_ref` | `Debug, Clone, Serialize, Deserialize` | `impl ActorRef` with `TYPE` and `Message`; `type` takes a literal or a constant |
| `message` | `Debug, Serialize, Deserialize, JsonSchema` | `#[serde(tag = "type")]` |
| `state` | `Debug, Serialize, Deserialize, JsonSchema` | nothing |

- `#[serde(..)]`, `#[schemars(..)]`, doc comments and more derives go **below** the macro and work as today. A derive
  that the user lists below it too, such as `Debug`, is not added twice. A `#[derive(Debug)]` above the macro is out of
  its sight and gives rustc's "conflicting implementations"; the guide says to put the macro first.
- `state` does **not** derive `Default`, although the long form above does. Of the states in this repository about a
  third have none, and it would break enums and fields without a default. Who needs it adds the line; without it
  `CounterState::default()` gives rustc's own hint, `#[derive(Default)]`. It also lets `state` serve nested types.

**Errors.** The macro refuses, at the place in the user's code, what compiles today and fails at the start or a send:

- `Add(i64)` in a message: ``a message is stored as a JSON object, so an `i64` needs a field name: write `Add { value:
  i64 }` ``. For the integers, floats, `bool`, `char`, `String` and `Vec`; by hand this fails at the first send.
- A ref with two fields, or an enum, without `#[serde(into = "String", try_from = "String")]`: ``the key of an actor is
  one string: keep one field, or convert the parts with ..``. A field with `#[serde(skip)]` does not count.
- `message` on a struct; a variant field named `type`; a `tag` of the user's own; a `type` or `message` that is missing;
  a type name outside `[a-z][a-z0-9._-]*`.

The first two are the "two most likely mistakes"; all get a compile-fail test with `trybuild`, a new dev-dependency.

**How.** `crates/cicada-macros` is a proc-macro crate on `syn` 3, `quote` and `proc-macro2`, which `serde_derive` builds
already. `cicada` gets the feature `macros`, its only default one, and re-exports the three at its root, not in the
prelude: `message` and `state` are too common as names. The module `cicada::message` stays; macros have a namespace of
their own. The expansion names serde and schemars as `::cicada::__private::{serde, schemars}`, hidden from the docs. K05
can keep that path through its facade. A renamed dependency needs `extern crate other as cicada;` in the crate's root.

**Tests.** `crates/cicada/tests/macros.rs` compares contract text and hash of both forms, for the counter and for a
family with renames, defaults, schema limits, a newtype and nested types; and runs one turn. The dev-dependencies of
`cicada-macros` are `cicada` and `trybuild` alone, so its own test crate `tests/actor.rs` is the crate without `serde`
and `schemars`.

**On the wire and in the store.** Nothing changes.

**What breaks.** Nothing for a `cicada` with default features. The other crates of the workspace depend on it without
the macros, so a user can turn them off. ADR 0120 replaces the line "no proc macro" of ADR 0003.
`scripts/ci/feature-builds.sh` also builds the core with `--no-default-features`.

**Docs.** The core guide leads with the macros and gets a section "Without the macros". The README has no Rust example
today; the counter becomes its first, in Quick start. The install guide and the README drop `serde` and `schemars` from
the dependency block and say when to add them. The examples of the repository stay as they are.

**Not taken.**

- `Default` in `state`, with an opt-out: an error the user must look up in exchange for one line saved.
- A fourth macro for nested types: the same as `state`, under another name.
- One `#[cicada::actor]` over a module: hides three plain types, and the brief leaves the `Actor` impl out.
- `#[derive(ActorRef)]`: the user would still need `serde` for the other derives.
- A `crate = path` argument, or `proc-macro-crate` to find the name: `extern crate .. as cicada` does it.
- Serde's field default for every state field: it would change the contract against the long form.
- Compile-fail doctests instead of `trybuild`: they do not check the message.
