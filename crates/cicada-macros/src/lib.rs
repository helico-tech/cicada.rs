//! The attributes `#[cicada::actor_ref]`, `#[cicada::message]` and `#[cicada::state]` (ADR 0120). Use them through
//! `cicada`, which re-exports them behind its default feature `macros`.
//!
//! Each writes what a user writes by hand, and nothing that would change the contract:
//!
//! ```
//! use cicada::prelude::*;
//!
//! #[cicada::actor_ref(type = "counter", message = CounterMsg)]
//! pub struct Counter {
//!     pub id: String,
//! }
//!
//! #[cicada::message]
//! pub enum CounterMsg {
//!     Add { amount: i64 },
//! }
//!
//! #[cicada::state]
//! #[derive(Default)]
//! pub struct CounterState {
//!     pub total: i64,
//! }
//!
//! assert_eq!(Counter { id: "a".into() }.address()?.as_str(), "counter/a");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The attribute comes first; `#[derive(..)]`, `#[serde(..)]` and `#[schemars(..)]` go below it. The expansion names
//! serde and schemars through `::cicada`, so a crate needs no dependency on them. A crate that renames the dependency
//! writes `extern crate its_name as cicada;` in its root.

mod expand;
mod serde_options;

use proc_macro::TokenStream;

/// The reference of an actor type: derives `Debug`, `Clone`, `Serialize` and `Deserialize`, and implements `ActorRef`.
///
/// `type` is the name of the actor type, a literal or a constant; `message` is its message family:
/// `#[cicada::actor_ref(type = "counter", message = CounterMsg)]`. The struct has one field, whose value is a string; it
/// is a unit struct for a singleton; or it converts itself with `#[serde(into = "String", try_from = "String")]`.
#[proc_macro_attribute]
pub fn actor_ref(args: TokenStream, item: TokenStream) -> TokenStream {
    expand::actor_ref(args.into(), item.into()).into()
}

/// The messages of an actor type: derives `Debug`, `Serialize`, `Deserialize` and `JsonSchema` for an enum and adds
/// `#[serde(tag = "type")]`.
///
/// A variant has named fields, holds one struct, or is empty.
#[proc_macro_attribute]
pub fn message(args: TokenStream, item: TokenStream) -> TokenStream {
    expand::message(args.into(), item.into()).into()
}

/// The state of an actor type, or a type inside a message or a state: derives `Debug`, `Serialize`, `Deserialize` and
/// `JsonSchema`.
///
/// It does not derive `Default`, as not every state has one: write `#[derive(Default)]` below it where you need it.
#[proc_macro_attribute]
pub fn state(args: TokenStream, item: TokenStream) -> TokenStream {
    expand::state(args.into(), item.into()).into()
}
