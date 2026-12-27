# Core: build an actor

Use `cicada` to define actors and embed a node, and its feature `test` to test them on virtual time.
If you just need a runnable binary, combine the actor below with [App](app.md).

## Define an actor type

An actor definition has four parts: a ref (its address), a message enum, state, and a handler.
The first message to a counter creates it, because the type says so with `create_on_send`. Its state and buffered
effects commit together after each successful handler.

With the [dependency line of an app on SQLite](../how-to/install.md#choose-the-features), put this in `src/main.rs`:

```rust,no_run
use cicada::prelude::*;

#[cicada::actor_ref(type = "counter", message = CounterMsg)]
pub struct Counter {
    pub name: String,
}

#[cicada::message]
pub enum CounterMsg {
    Add { amount: i64 },
}

#[cicada::state]
#[derive(Default)]
pub struct CounterState {
    #[serde(default)]
    pub total: i64,
}

pub struct CounterActor;

impl Actor for CounterActor {
    type Ref = Counter;
    type State = CounterState;

    fn create_on_send() -> Option<CounterState> {
        Some(CounterState::default())
    }

    async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult {
        match message {
            CounterMsg::Add { amount } => turn.state_mut().total += amount,
        }
        Ok(())
    }
}

fn main() -> std::process::ExitCode {
    cicada::app::App::new().host(CounterActor).run()
}
```

Start the node, then send to a counter and read it from another terminal:

```sh
cargo run -- dev
# In another terminal:
cargo run -- send counter/a --type Add --payload '{"amount":5}' --wait
cargo run -- get actor counter/a -o json
```

The counter `a` starts with the state of `create_on_send`. `--wait` prints whether the handler succeeded; then
`state.total` is 5. A counter that must start with another state is created explicitly, before its first message:

```sh
cargo run -- create actor counter/b --state '{"total":100}'
```

The commands find the node on their own, as it runs on this
machine; see [the command line](app.md#command-line-and-terminal-ui).
`dev` needs no setting: it keeps its store in `./.cicada/dev.db` and checks no tokens. After a change of your state or
message types, start it again: it takes the new contract without a higher `VERSION`
([dev](app.md#start-a-node-while-you-develop)). To run the node anywhere else, use `serve`, with tokens from
[`App::tokens`](app.md#authentication).

**The macros.** They add what serde and the contract need, and nothing else:

| Macro | On | Adds |
| --- | --- | --- |
| `actor_ref` | The ref | `Debug`, `Clone`, `Serialize`, `Deserialize` and the trait `ActorRef`; `type` is a text or a constant |
| `message` | The enum of messages | `Debug`, `Serialize`, `Deserialize`, `JsonSchema` and `#[serde(tag = "type")]` |
| `state` | The state, and each type inside a message or a state | `Debug`, `Serialize`, `Deserialize`, `JsonSchema` |

- **The macro goes first.** Put `#[derive(..)]`, `#[serde(..)]` and `#[schemars(..)]` below it. A `#[derive(Debug)]`
  above it gives the error "conflicting implementations".
- **`Default` is your own line**, because not every state has a sensible empty value. With it, Rust code can create the
  counter with `CounterState::default()`.
- **A message has named fields**, `Add { amount: i64 }`, holds one struct, `Import(Import)`, or is empty, `Reset`. The
  compiler refuses `Add(i64)` and says what to write.
- **You need no `serde` or `schemars`** in your `Cargo.toml`, until you name one of them yourself.

You can also write all of it [without the macros](#without-the-macros).

**Addressing.** The ref serializes as one string: a struct with one string field or a string newtype.
A unit ref is a singleton at `type/_`. Keys are non-empty; reserved characters are percent-encoded, and `:` is literal.
For a composite key, implement conversion to one string; see [fanout.rs](../../examples/src/fanout.rs).

**State.** Every actor has state. Use `NoState {}` for an actor without data; state cannot be JSON `null`.
Use defaults for new fields and keep [state samples](#state-samples) from earlier versions.

### Without the macros

The macros write what you can write yourself. This is the same `Counter`, `CounterMsg` and `CounterState`, with `serde`
and `schemars` in your `Cargo.toml`:

<!-- doctest
# use cicada::prelude::*;
@@23
# struct CounterActor;
# impl Actor for CounterActor {
#     type Ref = Counter;
#     type State = CounterState;
#     async fn handle(&self, _: &mut Turn<Self>, _: CounterMsg) -> HandlerResult { Ok(()) }
# }
# mod with_macros {
#     use cicada::prelude::*;
#     #[cicada::actor_ref(type = "counter", message = CounterMsg)]
#     pub struct Counter { pub name: String }
#     #[cicada::message]
#     pub enum CounterMsg { Add { amount: i64 } }
#     #[cicada::state]
#     pub struct CounterState { #[serde(default)] pub total: i64 }
#     pub struct CounterActor;
#     impl Actor for CounterActor {
#         type Ref = Counter;
#         type State = CounterState;
#         async fn handle(&self, _: &mut Turn<Self>, _: CounterMsg) -> HandlerResult { Ok(()) }
#     }
# }
# use cicada::actor::contract_of;
# assert_eq!(contract_of::<CounterActor>().unwrap(), contract_of::<with_macros::CounterActor>().unwrap());
-->
```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Counter {
    pub name: String,
}

impl ActorRef for Counter {
    const TYPE: &'static str = "counter";
    type Message = CounterMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
pub enum CounterMsg {
    Add { amount: i64 },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct CounterState {
    #[serde(default)]
    pub total: i64,
}
```

Both forms have the same contract and the same stored JSON, so you can change a type from one to the other without a
new `VERSION`, and mix them in one program. Write a type by hand when it needs something the macros do not give, such as
a `Debug` that hides a field, or a `TYPE` that a trait computes. The compiler then checks less. A message like
`Add(i64)` and a ref with two fields compile, and fail when the node starts. `Add(String)` and `Add(bool)` fail only
when they are sent.

### Create an actor

There are two ways an actor comes into being:

| | With `create_on_send` | Explicitly |
| --- | --- | --- |
| How | The first message creates it | `system.create(&counter, &CounterState { total: 100 })`, or `turn.create` in a handler |
| First state | The same for every actor of the type | Any state, such as the customer of an order |
| Parent, [pin](#pin-an-actor-to-an-executor), [labels](#label-an-actor) | None | As you give them |

Without `create_on_send` a message to an actor that does not exist is refused: `system.send(..).await?` stops with an
error that names the actor, and a turn that sends one fails and commits nothing. Where an absent actor is no fault,
match on the variant ([all kinds of refusals](#the-actor-api-of-start-up-code)):

<!-- doctest
# async fn example(system: &cicada::ActorSystem) -> anyhow::Result<()> {
@@9
# Ok(()) }
-->
```rust,no_run
use cicada::ActorApiError;
use cicada_examples::sync::{Reports, ReportsMsg};

let reports = Reports { tenant: "acme".into() };
match system.send(&reports, ReportsMsg::SyncFinished { imported: 5 }).await {
    Ok(receipt) => println!("sent as {}", receipt.id),
    Err(ActorApiError::NoSuchInstance(_)) => println!("the tenant is gone"),
    Err(e) => return Err(e.into()),
}
```

With it ([ADR 0118](../adr/0118-a-message-can-create-its-actor.md)):

- **Every message creates.** It does not matter whether it comes from a node, a turn, HTTP or an operator's retry, nor
  whether the sender hosts the type. A message that is refused, such as one with a wrong payload, creates nothing. A
  notification of a [watch](#watches) creates nothing either.
- **The create and the message are one transaction.** Two sends at the same moment create one actor and deliver both.
- **A delayed message creates the actor at once** and is delivered later. Until then the actor has its first state.
- **You can still create explicitly.** An actor that is there keeps its state.
- **A deleted actor comes back.** The next message starts a new life with the first state. So do not use
  `create_on_send` for a type that ends itself and can still get late messages. A message that repeats the id of an
  earlier one creates nothing while the outcome of that one is retained.
- **The first state is part of the contract.** Return the same value each time, without a clock or a random id: a node
  does not start otherwise. To add, change or remove it, [raise the version](#change-a-type), but only once every node
  of the store runs a version of Cicada that knows it ([upgrading](../how-to/upgrading.md#upgrade-to-0410)).

### Design an actor

For choosing several actors and their protocols, read [Design with actors](design.md); this section covers one type.

Choose the key for the work that must run serially: one account, import or document. Different keys can run in parallel.
Keep dependencies on the actor struct and durable progress in state. A handler processes one bounded piece of work;
send the next piece to yourself when it must survive a crash.

| Design decision | Rule of thumb | Example |
| --- | --- | --- |
| Consistency boundary | Keep data for one invariant together; cross-actor agreement requires messages | [Saga](../../examples/src/saga/) |
| Key | Use a stable tenant/order id; distinguish reused identities when work from an old life can remain | [Registry](../../examples/src/registry.rs) |
| State size | Keep bounded history, child actors or references to external data | [Fan-out](../../examples/src/fanout.rs) |
| Turn size | Process one bounded piece and queue the next; a singleton serializes all its work | [Paged import](../../examples/src/sync.rs), [singleton](../../examples/src/singleton.rs) |
| Message content | Carry the command/fact and data the receiver needs, including an explicit reply address when forwarding | [Request/reply](../../examples/src/reply/) |

Internal effects commit once; external calls can repeat after an abandoned claim or a [retry](#retry).
Use `turn.message().id`, a flow step's key, or a business id that must deduplicate across messages. Attempt numbers,
clocks and new random ids do not protect repeated work. Put separate durable steps between external effects that
must retain independent progress; see [steps.rs](../../examples/src/steps.rs).

A turn cut off at its maximum duration is a failed run: the [retry policy](#retry) of the message, or else of its type,
decides whether it runs again. A handler that returns only after the maximum (blocking code) fails without replay. Use
`spawn_blocking` for blocking work, but remember that cancelling its await does not stop the underlying call. Exact
rules are in [turn semantics](../architecture.md#turn-semantics).

Wait durably with [timers](#timers) or [flow sleep](actors.md#durable-sleep), rather than keeping a handler open to wait
for time or another actor. Bounded service calls within the turn timeout are fine.
Reading old state with serde defaults does not make its contract equal: a changed contract needs a raised
[version](#change-a-type) or another [contract deployment plan](../operations.md#changing-a-contract). Check the
[ready-made actors](actors.md) first when one matches the job.

| In a handler | Use |
| --- | --- |
| Read the address or state | `self_ref()`, `self_address()`, `state()` |
| Change state | `state_mut()`, `set_state(..)` |
| Send | `send`, `send_with`, `send_self`, `send_self_with` |
| Send to a runtime address | `send_to` or `send_raw` (async registry lookup) |
| Create | `create`, `create_child`; `_with` variants take `CreateOptions`; `create_raw` variants take runtime addresses |
| End this actor | `stop()` |
| Refuse this message permanently | `return Err(turn.fail("reason"))` |
| Read envelope data | `message()` — id, sender, counters, headers, correlation and cause |
| Read the executor id | `node_id()` — node id locally, worker id on a worker |
| Read time | `now()` is fixed at claim; `current_time()` adds elapsed turn time |

A `delay` counts from commit; `at` is absolute. Use `delay` for a wait after long work, rather than adding to `now()`.
The exact outcome rules live in [turn semantics](../architecture.md#turn-semantics).

### How deep a value can be

Payloads and states can contain at most **64 nested arrays/objects**, with no NUL in strings or keys.
Sends and creates reject invalid values; a handler producing invalid state fails without changing stored state.
Registered schemas have a separate limit of 120 levels.

For untrusted text and JSON, such as agent output, files or a repository's content, use
`cicada::runtime::limits::storable_text` and `storable_value`. Both replace each NUL with U+FFFD.
`storable_value(&value, max_depth)` also refuses a value deeper than `max_depth` with `NotStorable::TooDeep`, never
cutting it, and two keys that become equal with `NotStorable::KeyClash`. Pass the room left at the value's place, such
as `MAX_DEPTH - 1` for a field of a struct state, and keep the JSON as text (`value.to_string()`) when it is refused:

```rust
use cicada::runtime::limits::{MAX_DEPTH, storable_value};
use serde_json::{Value, json};

let untrusted = json!({ "note": "a\u{0}b" });
let kept = match storable_value(&untrusted, MAX_DEPTH - 1) {
    Ok(value) => value,
    Err(_) => Value::String(untrusted.to_string()),
};
assert_eq!(kept, json!({ "note": "a\u{FFFD}b" }));
```

Neither helper bounds length: the store does not bound the strings of a payload or a state. A value nested inside
other levels, such as a field inside a field or a `Failed`, has less room than `MAX_DEPTH`.

A `Failed` wraps a payload one level deeper. If you keep it in state, account for that wrapping; the ready-made
[dead letters](actors.md#dead-letters) store deep payloads as text. Legacy data is covered in the
[upgrade procedure](../how-to/upgrading.md).

Avoid recursive untagged enums: decoding invalid input can take exponential time. Bound the depth of JSON you build
in code too; extremely deep values can overflow the stack during serialization or drop.
Finite floats round-trip exactly through JSON text; PostgreSQL normalizes negative zero to zero.

## Child actors

`turn.create_child(&child, &state)` gives the child a permanent parent. Deleting or stopping the parent removes its
whole tree and purges those mailboxes atomically. An existing actor with another parent, or no parent, is never adopted:
the commit fails. `create` makes an independent actor.

Pause, resume and purge affect only one actor. `list_children` returns direct children, paged by address.
See the [fan-out example](../../examples/src/fanout.rs). Children do not inherit a parent's pin; use
`create_child_with` with explicit [placement options](#pin-an-actor-to-an-executor). They do inherit its
[labels](#label-an-actor).

### A key for a child

A child's key must be stable: a turn that runs again must reach the same child, so never use a random key. Joining the
parent's key and a name by hand makes keys grow at each level. `ActorAddress::child_key(name)` gives 12
characters from the parent's address and a name the parent chooses, the same on every node and after a restart
([ADR 0099](../adr/0099-a-child-key-from-a-parent-and-a-name.md)):

<!-- doctest
@@2
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust
let parent = cicada::ActorAddress::parse("runs.run/monorepo-5924")?;
assert_eq!(parent.child_key("triage-3"), "ybstdfenyfhm");
```

In a turn, use `turn.self_address().child_key("triage-3")`; in a flow, `step.address().child_key("triage-3")`. Any
ref whose key is one string takes it. Give the child [labels](#label-an-actor) to say what it is about: the key no
longer does.

- **The name must be unique across every life of the parent's key.** After the parent is deleted and created again,
  the same name gives the same key. Use something unique to the piece of work, such as a finding id, not a counter
  that restarts.
- **Keys of one type share one space.** Two children of one type collide with a chance of about n²/2⁶¹: one in two
  million at a million children of one type. A collision across parents rejects the commit when both are created as
  children (`create_child`, a flow's `Target::child`), as for any child create of an actor with another parent. An
  independent create with a colliding key reaches the other actor silently, and two names of one parent that collide
  reach one child.

## Watches

A watcher’s message family declares both `Failed(cicada::Failed)` and `Stopped(cicada::Stopped)`.
Use `turn.watch(target)` / `unwatch(target)`, or the corresponding `ActorSystem` operations from outside a turn.

| Target | Notification |
| --- | --- |
| One address, `worker/a` | Final failures and removal (`Stopped`) |
| Type prefix, `billing` | Failures of `billing` and `billing.*`, excluding `billings` |
| `*` | Every final failure |

A watch survives deletion and recreation of its target; deleting the watcher removes its watches.

When a turn must learn that one actor ends but is not sure it is still there, use `turn.watch_existing(&actor)`
([ADR 0063](../adr/0063-a-watch-of-an-actor-that-must-exist.md)). If the actor is there at the commit, it is a
plain watch. If it is gone, the same commit writes the watcher a `Stopped` with the cause `deleted` and `by` null, and
keeps no watch. So a pool that gives a run a place and watches it frees the place even when the run went before the
pool's turn; a plain watch would land on nothing and never tell. It takes one actor: a type prefix or `*` is refused
at the call, and the turn goes on. An actor created in the same turn is not there yet and gives a `Stopped`, so use
`watch` for it. The watcher cannot tell "gone before the watch" from a delete by an outside caller, and a later
create of that address is not watched. See [the public API tests](../../crates/cicada-core/tests/watch_existing.rs).
Notifications commit with their event. Retried or cancelled messages do not notify, and a notification that fails
notifies nobody. Inspect its outcome directly. `Failed.cause` distinguishes handler, node, refused, timeout, message,
state, commit and claim-limit failures; see the [cause table](../architecture.md#turn-semantics).
Adding the two variants changes your contract. [Supervision](../../examples/src/supervision.rs) shows the full setup.

## Control effects

| Call | At commit |
| --- | --- |
| `pause(&actor)` | Stop new claims; let the running turn finish |
| `resume(&actor)` | Allow claims again |
| `purge(&actor)` | Purge pending messages except the running one |
| `delete(&actor)` | Remove the actor, descendants and mailboxes; fence running turns |

The `_at` variants take raw addresses. Missing targets are ignored. To hold every actor of a type, also one
created later, an operator [pauses the type](../operations.md#pause-a-type); in host code call
`ActorSystem::pause_type` and `resume_type`. To act on
[many actors at once](../operations.md#pause-resume-or-delete-many-actors), by address, prefix or label, call
`bulk_pause_actors`, `bulk_resume_actors` or `bulk_delete_actors`. No turn can do these. Nor can a turn write the state of another actor; an
operator can [repair one](../operations.md#repair-the-state-of-an-actor), with `ActorSystem::replace_state` in host
code. A turn stops itself with `stop()`, and cannot delete an ancestor. To restart a child, call `delete` then
`create_child`; creating before deleting is invalid. A send to an actor that the turn deletes and does not create again
fails the turn, unless its type has [`create_on_send`](#create-an-actor): then it starts a new life. Effects apply in a
fixed order, regardless of call order: [turn semantics](../architecture.md#turn-semantics). An old handler may briefly
continue after deletion, but cannot commit. Its external calls still need idempotency.

## Open a store and run a node

Open the store, build and start the system, then stop the system before closing its store.
For most binaries, [App](app.md) owns this lifecycle for you. To embed directly:

```rust,no_run
use cicada::{ActorSystem, Store};
use cicada::store::SqliteOptions;
use cicada_examples::sync::ReportsActor;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let store = Store::sqlite("actors.db", SqliteOptions::default()).await?;
    let system = ActorSystem::builder(store.clone()).host(ReportsActor).build();
    system.start().await?;
    tokio::signal::ctrl_c().await?;
    system.stop().await;
    store.close().await;
    Ok(())
}
```

`ReportsActor` is from [sync.rs](../../examples/src/sync.rs). Select the `sqlite` or `postgres` feature to open that store.
`start()` checks every hosted type against the registry before it registers any. The registered contract, or a higher
[version](#change-a-type) that replaces it, starts; anything else is `StartProblem::ContractConflict`, whose reason
names the rule, and nothing is registered.
`Store` clones share one backend; `ActorSystem` clones share one node. The caller owns the store.
For shutdown deadlines and a cancelled `close()`, see [shutdown guidance](../operations.md#shutdown-and-probes).

### The actor API of start-up code

Two traits hold the calls that work the same on a node and over HTTP
([ADR 0086](../adr/0086-one-actor-api-for-start-up-code.md)):

- `cicada::ActorCalls`: create, send, watch, read and delete. Code of yours that only calls actors takes a
  `&dyn ActorCalls`; `ActorSystem` and [`ActorClient`](http.md#the-client) implement it.
- `cicada::ActorApi`: those calls with the node or worker they run in. Start-up code, [App](app.md#run-it-as-a-binary)'s
  `on_start` hooks and background tasks, gets it as an `Arc<dyn ActorApi>`. `ActorSystem` implements it, and over HTTP
  [`HttpActorApi`](http.md#the-actor-api-over-http). Pass it on as `&*api` where a `&dyn ActorCalls` is asked.

| Call of `ActorCalls` | Result |
| --- | --- |
| `create_actor_with(address, state, options)` | `true` when created, `false` when the actor existed and was left untouched |
| `send_message(to, message_type, payload, options)` | A `SendReceipt { id, deliver_at, duplicate }`; a repeated id is `Ok` with `duplicate: true` |
| `watch(target, watcher)` | `true` when the watch is new |
| `read_state(address)` | The state as JSON, or `None` when the actor does not exist |
| `delete_actor(address)` | `true` when it was deleted, with the children its turns created, `false` when it did not exist |

| Added by `ActorApi` | Result |
| --- | --- |
| `node_id()`, `hosted_types()` | As on `ActorSystem` |
| `store_node()` | `Some(ActorSystem)` on a node on the store, otherwise `None` |

The typed `create`, `create_with`, `send`, `send_with` and `delete` are methods of `dyn ActorCalls` and `dyn ActorApi`
themselves, so an `Arc<dyn ActorApi>` needs no import. The `create`, `send` and `watch` of `ActorSystem` itself give the
same results. Its raw calls, `create_actor`, `send_message` and `set_watch`, give each refusal as a value instead, in a
`CreateActorResult`, `SendResult` or `WatchResult`: use them to tell an unknown message type, a payload that does not
match and a repeated id apart.

<!-- doctest
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@16
# Ok(())
# }
-->
```rust
use cicada::store::MessageId;
use cicada::{ActorApi, SendOptions};
use cicada_examples::sync::{Reports, ReportsActor, ReportsMsg, ReportsState};
use cicada::test::TestActors;

let test = TestActors::builder().with(|node| node.host(ReportsActor)).build().await?;
let api: &dyn ActorApi = test.system();
let reports = Reports { tenant: "acme".into() };
assert!(api.create(&reports, &ReportsState::default()).await?); // created
assert!(!api.create(&reports, &ReportsState::default()).await?); // existed, left untouched
let once = SendOptions::new().id(MessageId::new("sync-1")?);
let first = api.send_with(&reports, ReportsMsg::SyncFinished { imported: 5 }, once.clone()).await?;
let again = api.send_with(&reports, ReportsMsg::SyncFinished { imported: 5 }, once).await?;
assert!(!first.duplicate && again.duplicate);
assert!(api.store_node().is_some()); // a node on the store
assert!(api.delete(&reports).await?); // deleted; `false` when there is none
```

A refusal is an error, `cicada::ActorApiError`, named by what failed:

| Kind | Meaning |
| --- | --- |
| `NoSuchType` | The type is not registered |
| `NoSuchInstance` | The target instance does not exist, and its type has no [`create_on_send`](#create-an-actor) |
| `Invalid` | The call was malformed or refused by a check (payload, schema, limits, an id used for another target or message type, a watcher type without `Failed` and `Stopped`): change it |
| `Unavailable` | Temporary: a retry can fix it, and a mutation may have applied |
| `Fatal` | A retry cannot fix it and it is not the caller's input, such as corrupt stored data or a node that cannot start |
| `TimedOut` | The time given to a wait ran out, such as [a wait for an outcome](#wait-for-an-outcome-or-a-state) or [a flow run's result](actors.md#start-a-run-and-await-its-result). No call of the two traits gives it |

On the store, `StoreError::Unavailable` is `Unavailable`, and `StoreError::Corrupt` and `OpError::Start` are `Fatal`;
`impl From<OpError> for ActorApiError` gives that mapping to a host's own `ActorApi`. The store side does not check
the schema of a type the node does not host. Work beyond these calls takes the node with `store_node()`.

### Wait for an outcome or a state

A send returns once the message is queued. A script, a test or a request handler that must know what happened can wait
for it, for at most the time you give:

<!-- doctest
# async fn example(system: &cicada::ActorSystem) -> anyhow::Result<()> {
@@20
# let _ = runs;
# Ok(()) }
-->
```rust,no_run
use std::time::Duration;

use cicada::store::OutcomeStatus;
use cicada::ActorApiError;
use cicada_examples::sync::{Reports, ReportsMsg, ReportsState};

let reports = Reports { tenant: "acme".into() };
let patience = Duration::from_secs(5);
match system.send_and_wait(&reports, ReportsMsg::SyncFinished { imported: 5 }, patience).await {
    Ok(outcome) if outcome.status == OutcomeStatus::Done => println!("handled"),
    Ok(outcome) => println!("{:?}: {:?}", outcome.status, outcome.error), // such as Failed, with the reason
    Err(ActorApiError::TimedOut(why)) => println!("{why}"),              // it may still run
    Err(e) => return Err(e.into()),
}

// In two steps, which keeps the id.
let sent = system.send(&reports, ReportsMsg::SyncFinished { imported: 7 }).await?;
let outcome = system.wait_outcome(&sent.id, patience).await?; // None: there is no record
let seen = |s: ReportsState| (s.runs.len() >= 2).then_some(s.runs);
let runs = system.wait_state(&reports, patience, seen).await?;
```

| Call | Gives |
| --- | --- |
| `send_and_wait(&actor, message, timeout)` | Sends, and gives how the message ended, an `OutcomeRecord`. A failed message is an `Ok`, with its reason in `error` |
| `wait_outcome(&id, timeout)` | The same for a message that is sent already, as `Some`, or `None` when there is no record |
| `wait_state(&actor, timeout, until)` | What `until` gives, once it returns `Some` for the actor's state |

- **When the time runs out** you get `ActorApiError::TimedOut`, whose text says what the last read saw, such as `it is
  pending; its last attempt failed: …`, or that the send had no answer. `wait_outcome` and
  `wait_state` only read, so nothing has changed and you can call them again.
- **Do not repeat `send_and_wait`.** Its time covers the send and the wait. After `TimedOut` or `Unavailable` the message
  may have been accepted and may still run, and another call sends a second one. The text names the message's id. To be
  able to go on, send in two steps with an id of your own (`SendOptions::id`): the store takes one message per id, so you
  can repeat that send and then call `wait_outcome`.
- **No record.** `wait_outcome` returns `None` at once for an id it cannot find. That is an unknown id, or a message that
  ended and whose record is gone, as with [`Retention::REMOVE_ON_DONE`](#message-persistence).
- **An actor that is missing.** `send_and_wait` and `wait_state` give `NoSuchInstance`; neither waits for an actor to
  appear. Only the send of `send_and_wait` creates one, when its type has [`create_on_send`](#create-an-actor). When the
  actor is deleted during the wait, `wait_state` gives `NoSuchInstance` too, but a message that had not ended has an end
  now: `send_and_wait` and `wait_outcome` give an outcome with the status `Purged`.
- **What `wait_state` sees.** A closure that waits only for success goes on after a failure, until the time runs out, so
  let it return `Some` for every end. A state that came and went between two reads is not seen.
- **How they read.** At once, for `send_and_wait` after its send, then after 50 ms and at most once a second, and once
  more when the time runs out. A read without an answer by then has one more second. A read that finds the store
  unavailable is tried again. The send of `send_and_wait` is not, on a node.
- **Something must run the turns.** On a `TestActors` node, call `test.run_until_idle()` before `wait_outcome` or
  `wait_state`. Beside any of the three you can run [`test.advance_time_by(…)`](#wait-in-a-test).

An `ActorClient` has [the same three calls](http.md#wait-over-http). For a flow run, use
[its handle](actors.md#start-a-run-and-await-its-result). Inside a handler, do not wait like this: an actor asks another
one with a message and gets the reply as a message.

### Pin an actor to an executor

Use a pin when a turn must act on a resource only one machine can reach. Give that executor a stable, unique
`NodeConfig::node_id` or `WorkerConfig::worker_id`, and create the actor with `CreateOptions`. Existing `create`
calls stay unpinned. To observe a machine, a local task sending readings needs no pin.

On a system that knows the [reports actor](../../examples/src/sync.rs), this creates work for `host-b`:

```rust,no_run
use cicada::{ActorSystem, CreateOptions, Turn};
use cicada::prelude::HandlerResult;
use cicada::store::NodeId;
use cicada_examples::sync::{Reports, ReportsActor, ReportsMsg, ReportsState};

async fn create_reports(system: &ActorSystem) -> anyhow::Result<()> {
    let reports = Reports { tenant: "acme".into() };
    let options = CreateOptions::new().pinned_to(NodeId::new("host-b")?);
    system.create_with(&reports, &ReportsState::default(), options).await?;
    system.send(&reports, ReportsMsg::SyncFinished { imported: 5 }).await?;
    Ok(())
}

// Called by a reports handler: explicitly keep its child on this executor.
fn create_child_here(turn: &mut Turn<ReportsActor>, child: &Reports) -> HandlerResult {
    let options = CreateOptions::new().pinned_to(turn.node_id().clone());
    turn.create_child_with(child, &ReportsState::default(), options)?;
    Ok(())
}
```

Only an executor whose id is `host-b` and which polls this type can claim the first actor. Others skip it before
claiming or changing its counters; it waits indefinitely if that owner never returns. `Turn::node_id()` is the
executing worker's id on a worker, including over HTTP, and never the server's id. Duplicate ids can run the actor on
different machines, one lease at a time; a pin is not authentication or a fence for outside effects.

A pin is non-blank, at most 200 characters and NUL-free. Invalid options return `ActorApiError::Invalid` from the
system or `TurnError::Invalid` at a turn call. Repeated creates leave an existing actor's state, parent and pin
untouched, and return `false`. Creates of one address in one turn must agree on pin and child status. A child never
inherits a pin. To move an actor, [delete and recreate](#control-effects) it as a new life; deletion removes its
mailbox and descendants. The raw variants are `create_actor_with` / `create_actor_checked_with` outside a turn and
`create_raw_with` / `create_child_raw_with` inside. The ready-made supervisor and event create protocols have no
placement option for the actors they create; a flow pins the actor a send creates with
[`Target::pinned_to`](actors.md#sending-to-actors).

### Label an actor

A key identifies an actor; labels say what it is about ([ADR 0098](../adr/0098-names-labels-and-parents.md)). Give them
at the create with `CreateOptions::label`, once per label, on any `_with` create. This creates the
[reports actor](../../examples/src/sync.rs) with two labels and reads them back:

<!-- doctest
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@10
# Ok(())
# }
-->
```rust
use cicada::{ActorRef, CreateOptions};
use cicada_examples::sync::{Reports, ReportsActor, ReportsState};
use cicada::test::TestActors;

let test = TestActors::builder().with(|node| node.host(ReportsActor)).build().await?;
let reports = Reports { tenant: "acme".into() };
let options = CreateOptions::new().label("repo", "monorepo").label("workflow", "sigrid");
test.system().create_with(&reports, &ReportsState::default(), options).await?;
let actor = test.system().get_actor(&reports.address()?).await?.expect("created");
assert_eq!(actor.labels["repo"], "monorepo");
```

- **Children inherit.** A child, typed or raw, has its parent's labels and its own, its own value winning: `kind=run`
  on the parent and `kind=fetch` on the child give the child `kind=fetch`. In a turn, that child is
  `turn.create_child_with(&child, &state, CreateOptions::new().label("kind", "fetch"))`. The store merges them at the
  commit, so a grandchild inherits through its parent, and a supervisor's children have the supervisor's labels. An
  independent create, and a create outside a turn, inherit nothing.
- **Bounds.** A name matches `[a-z][a-z0-9._-]*`, the rule of a type name, at most 100 characters. A value has 1 to 100
  characters and no control character. An actor has at most 16 (`cicada::runtime::limits::MAX_LABELS`), inherited ones
  included. A bad label fails the call, `TurnError::Invalid` in a turn and `ActorApiError::Invalid` outside one, and nothing
  is created. A child whose own and inherited labels are more than 16 makes the commit rejected, so the turn fails.
- **Fixed for a life.** An actor that exists keeps its labels on a later create, as it keeps its pin: keep a changing
  fact in state. Creates of one address in one turn must agree on their labels. A delete and create starts a new life
  with the new create's labels.
- **Reading.** `ActorSnapshot::labels`, from `get_actor` and `list_actors_with_state`; to find actors by them, see
  [list actors by labels](#list-actors-by-labels). Names starting with `cicada.` are for Cicada's own actors.

A flow labels the actor a send creates with [`Target::label`](actors.md#sending-to-actors). Over HTTP a create takes
[`labels`](http.md#http-api), and the command line takes [`--label`](app.md#command-line-and-terminal-ui).

### List actors with their state

`list_actors` returns addresses. Use `list_actors_with_state(filter, cursor, limit)` for complete snapshots in one read
per page. Keep the filter and pass each page’s `next` cursor to the next call. A prefix is a filter: prefixes are
literal address prefixes, and [labels](#list-actors-by-labels) can narrow them.

Rows in a page share a committed snapshot; pages do not. Versions count state writes of one actor life, restart at 0
on recreation, and do not track pause/resume. Pick small pages for large states. One unreadable row fails the page.

Each snapshot (`ActorSnapshot`, from `get_actor` and `list_actors_with_state`) has `last_turn_at`: when the
actor's latest turn ended, the store time of its commit
([ADR 0094](../adr/0094-an-actor-keeps-the-time-of-its-last-turn.md)). A dashboard reads it from the listing instead
of reading outcomes, which retention removes:

<!-- doctest
# async fn show(system: &cicada::ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
@@4
# Ok(())
# }
-->
```rust
let page = system.list_actors_with_state("job/", None, 100).await?;
for actor in &page.items {
    println!("{} last turn: {:?}", actor.address, actor.last_turn_at);
}
```

| Sets `last_turn_at` | Leaves it |
| --- | --- |
| A done, failed or cancelled turn, and a retried attempt | A claim, a renewal, a release or a lost claim |
| A claim-limit failure, which runs no handler | A cancel of a pending message; a purge, pause, resume or [replace of the state](../operations.md#repair-the-state-of-an-actor) from outside |
| A turn that pauses, resumes or purges its own actor | Another actor's turn, even one that pauses or purges this one |

It is the latest commit of a turn, not the latest handler run, and equals the `finished_at` of the outcome that commit
wrote; a retried attempt writes no outcome. A turn that never commits, on a node that died or with a lease given back,
leaves it. It is `None` before the first turn, for a new life of the address (a delete and a create, or a supervisor's
restart in one commit), and for an actor whose last turn came before its store kept this time.

### List actors by labels

Both listings take a `cicada::ActorFilter`: a prefix and [labels](#label-an-actor), all of which must
match. A prefix converts into a filter, so `list_actors("runs.", None, 100)` lists by the prefix alone. Add labels to
list every actor of one repository or one finding, across types and levels. With `reports/acme` labelled `repo=monorepo`
and `reports/globex` without labels:

<!-- doctest
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# use cicada::CreateOptions;
# use cicada_examples::sync::{Reports, ReportsActor, ReportsState};
# let test = cicada::test::TestActors::builder().with(|node| node.host(ReportsActor)).build().await?;
# let system = test.system();
# let labelled = CreateOptions::new().label("repo", "monorepo");
# system.create_with(&Reports { tenant: "acme".into() }, &ReportsState::default(), labelled).await?;
# system.create(&Reports { tenant: "globex".into() }, &ReportsState::default()).await?;
@@5
# Ok(())
# }
-->
```rust
use cicada::ActorFilter;

let filter = ActorFilter::prefix("reports/").label("repo", "monorepo");
let page = system.list_actors_with_state(filter, None, 100).await?;
assert_eq!(page.items.len(), 1); // reports/acme
```

Every label must match; `ActorFilter::new()` has no prefix, and a name given twice keeps its last value. A child is
found by the labels it inherited. Order, cursors and limit stay as without labels. A label beyond the bounds of a
label, or more than 16, is `OpError::Invalid`.

- **SQLite has no index for labels.** A filtered listing scans its prefix range, and a filter without a prefix scans
  the whole table on every page: give a prefix where one fits. PostgreSQL uses the GIN index of migration 12.
- **Paused actors.** `ActorFilter::new().paused(true)` lists only the actors that are paused by themselves, and
  `.paused(false)` the others, with a prefix and labels or without. The paused ones have an index of their own on both stores.
- **Equality only.** There is no not-equal, set of values or label-present filter. The children listing, `stats`, the
  change feed, messages and outcomes do not filter by labels.

### Follow changes

Subscribe to `changes(prefix)` **before reading**. On the initial `Resync`, replace your view by listing the prefix;
then process queued hints. On `Changed { address }`, reread that actor, or remove it from the view if it is gone.
On every later `Resync`, list again.

Hints are best effort, without replay, state or versions. They cover committed actor changes, not mailbox or lease
changes. A turn that writes no state publishes no hint, though its commit moves the actor's
[`last_turn_at`](#list-actors-with-their-state): a view kept up by hints can show an older one, so a dashboard that
shows it rereads the state listing now and then. Memory/SQLite cover one `Store` and its clones; PostgreSQL covers
upgraded nodes on the same schema.
`stop()` leaves the feed open; `Store::close()` ends it. Keep a periodic full read for separately opened SQLite stores,
older PostgreSQL writers or manual SQL. See [HTTP changes](http.md#follow-changes-over-http) for browser consumers.

### Projections: lists for a screen

A screen often needs a list that no single actor holds in the right shape: one actor that becomes many rows, a list
over several types, or rows that need a file. Reading every actor's state per request is slow (about 0.5 s at 5,000
actors). Declare a **projection** instead ([ADR 0102](../adr/0102-projections-rows-an-app-shapes.md)): a
function from one actor of its source types to any number of rows. Cicada runs it outside the turn, soon after a commit
changed the actor, and replaces that actor's rows in one transaction. This one lists the findings of each repository:

<!-- doctest
# async fn example(store: cicada::Store) -> Result<(), Box<dyn std::error::Error>> {
# use cicada::prelude::*;
# use serde::{Deserialize, Serialize};
# #[derive(Serialize, Deserialize, JsonSchema)]
# struct FindingRow { repo: String, state: String, title: String }
# #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
# struct Finding { id: String, severity: i64, state: String, title: String }
# #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
# struct RepoState { name: String, findings: Vec<Finding> }
# #[derive(Debug, Clone, Serialize, Deserialize)]
# struct SigridRepo { name: String }
# impl ActorRef for SigridRepo { const TYPE: &'static str = "sigrid.repo"; type Message = RepoMsg; }
# #[derive(Debug, Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum RepoMsg { Found { finding: Finding } }
# struct SigridRepoActor;
# impl Actor for SigridRepoActor {
#     type Ref = SigridRepo;
#     type State = RepoState;
#     async fn handle(&self, turn: &mut Turn<Self>, message: RepoMsg) -> HandlerResult {
#         let RepoMsg::Found { finding } = message;
#         turn.state_mut().findings.push(finding);
#         Ok(())
#     }
# }
@@26
# let _ = page;
# Ok(())
# }
-->
```rust
use cicada::{ActorSystem, HandlerError};
use cicada::projection::{Projection, Rows, SourceActor};

struct CodeFindings;

impl Projection for CodeFindings {
    const NAME: &'static str = "code-findings";
    const VERSION: u32 = 1; // raise it and the rows are built again
    const FILTERS: &'static [&'static str] = &["repo", "state"];
    type Row = FindingRow;

    fn sources(&self) -> &[&str] {
        &["sigrid.repo"]
    }

    async fn rows(&self, repo: &SourceActor) -> Result<Rows<FindingRow>, HandlerError> {
        let state: RepoState = serde_json::from_value(repo.state.clone())?;
        Ok(state.findings.iter().fold(Rows::new(), |rows, f| {
            let row = FindingRow { repo: state.name.clone(), state: f.state.clone(), title: f.title.clone() };
            rows.row(&f.id, f.severity, row)
        }))
    }
}

let system = ActorSystem::builder(store).host(SigridRepoActor).project(CodeFindings).build();
let page = system.rows::<CodeFindings>().filter("repo", "monorepo").limit(50).page().await?;
```

`FindingRow` is a serde type with a `JsonSchema`; `RepoState` is the state of the `sigrid.repo` actor.
`App::project` declares one in an [app](app.md#projections-in-an-app). The rules:

- **Sources.** `sources` names the types the rows are made from; an `App` refuses to start with one it does not host.
  When another program hosts some of them, such as a worker in another language, name those in `external_sources` as
  well, a method that gives none by default. A mistyped external source gives no error, only no rows. A node that hosts
  types logs at its start each external source whose type is not registered yet; a node without types does not check.
  A projection can also [take types by their contract](#types-found-by-their-contract).
- **Rows.** A key is unique within its actor (1 to 256 bytes; a key given twice is an error of that actor). The order
  is one `i64`: a read sorts by `(ord, source, key)`, or the reverse with `.descending()`. An actor has at most 10,000
  rows and 16 MiB of them, and a row at most 64 KiB.
- **Filters.** Each name in `FILTERS` (at most 8, `[a-zA-Z][a-zA-Z0-9_]*`) is a top-level field of the row's JSON. A
  string is its value; a missing field or `null` gives none; any other type is an error of that actor. A read that
  filters by a name that is not declared, or by one name twice, fails with `RowsError::Invalid`, whose text names the
  declared filters. A read can also [filter by the actor and the order](#filter-and-count-rows).
- **When rows change.** Soon after the commit, not in it: a read right after a send may still see the old rows, and a
  busy actor's rows may lag by one call. A scan at start, after every `Resync` of the change feed, every 60 s and when a
  retry fixed the last failing actor finds every actor whose rows were not made from its current snapshot. So a restart,
  a missed hint and a new version are the same case. Deleting an actor removes its rows in the delete's transaction.
  Rows that stay the same are not written again and send no hint: put no time of the call in a row. A hint that comes
  though nothing changed is possible, as after a restart.
- **The read.** `system.rows::<P>()` takes [conditions](#filter-and-count-rows), `.descending()`, `.after(cursor)` and
  `.limit(n)` (1 to 1,000, default 100); `.page()` gives a `RowsPage { version, complete, items, next }`, each item a
  `ProjectedRow { source, key, ord, row }`. It reads the highest complete version, built by any node. While no version
  is complete it reads `P::VERSION` as far as it is built (`complete: false`), and before the first write an empty page.
  A read needs no declared projection, so any node can read.
- **Raising `VERSION`.** The new version is built beside the old one, which reads serve until a scan of the new one went
  through every actor with none failing. Completing it removes the old rows. A cursor of the old version then fails
  with `RowsError::VersionChanged`: read again from the first page. `VERSION` only rises: a node whose version is below
  a complete one stops and writes nothing, so roll back by raising `VERSION` again, never by lowering it. Dropping a
  source type or changing `FILTERS` without raising `VERSION` leaves the rows already written as they are.
- **A `Row` that changes.** A read decodes every row of the version it serves as `P::Row`: also rows older code wrote,
  until the new version completes, and during a rolling deploy a newer complete version's rows on an older node. Give an
  added field `#[serde(default)]`; a row that does not decode fails the page with `RowsError::Invalid`.
- **What `rows` may read.** Every node with a store that declares the projection runs it: `serve`, `worker --store`
  and a node that hosts no type. There is no lease; the store refuses an older result. So `rows` reads only the actor
  and what every such node can reach: a node that cannot reach a file fails that actor for good.
- **Errors.** An error, a panic or a time-out (60 s) of `rows`, rows the store refuses, or an actor the store reads as
  corrupt keep that actor's old rows. It is tried again after 1 s, doubling to 5 min, with a warning in the log each
  time. A failing actor keeps its version from completing, so the older version stays served. A store error, such as
  a lost connection, ends the work under way, and a scan follows after the same back-off.
- **The status.** `system.projections()` gives a `ProjectionStatus` per declared projection: its `version`, the
  `served_version`, `state` (`Building`, `Complete` or `Stopped`), `behind` (the actors the last scan found behind),
  `failing` with up to 10 `failing_actors` (each with its error and `next_try`), `last_scan_at`, and `sources`, the
  types it names and those the last scan found that it takes. `system.undeclared_projections()` lists the projections
  that are stored and that this node does not declare, with their versions.
- **Connections.** A node needs one PostgreSQL connection more per declared projection; the pool warning at start
  and the default pool of `App` count them, also on a node that hosts no type.

Not provided: rows made from several actors together, sums (read the rows and add them up), rows that outlive their
actor, rows in the same commit as the actor, reading one's own write, and any order across actors. A screen that must
show its own write at once reads the actor.

#### Types found by their contract

A projection over types that you do not know when you write it, such as every flow of a team, takes them by their
contract. Give no names in `sources` and answer in `takes`, which gets a `cicada::contract::Contract`. This one lists
the actors of every type that has a message `Approve`:

<!-- doctest
# use cicada::projection::{Projection, Rows, SourceActor};
# use cicada::HandlerError;
# struct Approvals;
# impl Projection for Approvals {
#     const NAME: &'static str = "approvals";
#     const VERSION: u32 = 1;
#     const FILTERS: &'static [&'static str] = &[];
#     type Row = String;
#     async fn rows(&self, actor: &SourceActor) -> Result<Rows<String>, HandlerError> {
#         Ok(Rows::new().row("actor", 0, actor.address.to_string()))
#     }
@@7
# }
# use cicada::contract::Contract;
-->
```rust
fn sources(&self) -> &[&str] {
    &[]
}

fn takes(&self, contract: &Contract) -> bool {
    contract.accepts("Approve")
}
```

- `takes` sees every type that is registered in the store, whoever hosts it: this node, another one, or a worker over
  HTTP. A type that is registered later appears with the first change of one of its actors, without a restart.
- A type that changes its contract counts by the new one within 60 seconds. When `takes` then refuses it, its rows stay
  until its actors are deleted, and each delete sends its [hint](#hints-of-new-rows).
- Answer from the contract alone, so that every node takes the same types. A panic counts as `false`, with one warning
  in the log for each contract of the type.
- A contract says nothing about old states. When `rows` cannot read the state of one actor, return no rows for it: an
  error keeps the version from completing.

#### Filter and count rows

A read takes any of these conditions, and gives the rows that pass all of them:

| Call | Only the rows |
| --- | --- |
| `.filter("state", "open")` | whose filter field has this value |
| `.filter_any("state", ["open", "proposed"])` | whose filter field has one of these values, at most 100 |
| `.prefix("sigrid.repo/mono")` | of actors whose address starts with this |
| `.label("team", "core")` | of actors that have this [label](#label-an-actor); repeat it for more |
| `.parent(&address)` | of the children of this actor |
| `.ord(3..)` | whose order is in this range |

`count_by` counts the rows that pass, for each value of a filter field:

<!-- doctest
# use cicada::projection::{Projection, Rows, SourceActor};
# #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
# struct FindingRow { state: String }
# struct CodeFindings;
# impl Projection for CodeFindings {
#     const NAME: &'static str = "code-findings";
#     const VERSION: u32 = 1;
#     const FILTERS: &'static [&'static str] = &["repo", "state"];
#     type Row = FindingRow;
#     fn sources(&self) -> &[&str] { &["sigrid.repo"] }
#     async fn rows(&self, _: &SourceActor) -> Result<Rows<FindingRow>, cicada::HandlerError> { Ok(Rows::new()) }
# }
# async fn example(system: cicada::ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
@@4
# Ok(())
# }
-->
```rust
let counts = system.rows::<CodeFindings>().filter("repo", "monorepo").count_by(&["state"]).await?;
for group in counts.groups {
    println!("{:?}: {}", group.values.get("state"), group.count); // Some("open"): 12
}
```

- A group has no zero: a value that no row has is not in the answer. Rows without the field are a group whose `values`
  leave it out. `count_by(&[])` gives one number for all rows. More than 1,000 groups are `RowsError::Invalid`.
- A count reads every row it counts, so it takes longer with more rows.
- On SQLite a page passes over the rows that do not match, so a page of a rare value reads many rows: some 10 ms at
  10,000 rows.
- `.version(2)` reads that version only, complete or not. Use it when the code cannot read the rows of the older
  version. Once a higher version is complete it fails with `RowsError::VersionRemoved`.

#### Hints of new rows

`system.projection("code-findings")` gives the `DeclaredProjection` of a projection this node declares (`None`
otherwise), with its `schema()`, its untyped `rows()` and its `changes()`: a stream of
`ProjectionChange::Changed { source }` and `ProjectionChange::Resync`. The node's own runner sends them, only after the
rows a read returns changed, so a read after a hint sees the change. Read the rows again on each item; `Resync` comes
first. The rules are those of the [HTTP stream](http.md#follow-a-projection). Under `TestActors`, `run_until_idle`
sends the hints of its scans, so a test can follow them on virtual time; a deleted source sends no `Changed` there.

#### Remove a projection the app no longer declares

A projection the app no longer declares keeps its rows: no node runs it and nothing removes it.
`system.remove_projection(name)` removes every stored version of a projection this node does not declare, with its rows,
and answers `RemoveProjectionResult::Removed { versions }`; `Declared` while this node declares it, `Absent` when none
is stored. Remove it only after every node runs without it ([remove a
projection](../operations.md#remove-a-projection)).

### The contract of a type

`contract_of::<A>()` generates state and message schemas. Every executor that runs a type's turns has exactly the
registered hash; schema descriptions are excluded from the hash. A compatible Rust change can still change the
contract: raise the type's [version](#change-a-type) with it. Pin it with [snapshots](#contract-snapshots) before
deployment.

The HTTP API checks registered schemas; the turn decodes with serde. Recursive message-family references are loosened
in per-message schemas, so nested messages rely on decoding. An unusable schema is not enforced at the HTTP door;
[sample tests](http.md#the-schema-check) catch this.

### Change a type

A type has a version, `Actor::VERSION`, 1 unless the type says otherwise
([ADR 0100](../adr/0100-a-version-per-type.md)). When a change alters the contract, such as a state field added with
`#[serde(default)]`, raise it:

<!-- doctest
# use cicada::prelude::*;
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize)]
# pub struct Invoice { pub id: String }
# impl ActorRef for Invoice { const TYPE: &'static str = "billing.invoice"; type Message = InvoiceMsg; }
# #[derive(Debug, Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# pub enum InvoiceMsg { Add { amount: i64 } }
@@21
# fn main() { assert_eq!(cicada::actor::contract_of::<InvoiceActor>().unwrap().version(), 2); }
-->
```rust
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct InvoiceState {
    pub total: i64,
    #[serde(default)] // states of version 1 have no due date
    pub due: Option<String>,
}

pub struct InvoiceActor;

impl Actor for InvoiceActor {
    type Ref = Invoice;
    type State = InvoiceState;
    const VERSION: u32 = 2; // InvoiceState gained `due`

    async fn handle(&self, turn: &mut Turn<Self>, message: InvoiceMsg) -> HandlerResult {
        match message {
            InvoiceMsg::Add { amount } => turn.state_mut().total += amount,
        }
        Ok(())
    }
}
```

A node's start compares its contract of each hosted type with the registered one:

| The node has | Its start |
| --- | --- |
| The registered contract | Starts |
| A higher version | Starts; its contract replaces the registration, which it logs at info |
| A lower version | Fails: `Type billing.invoice: version 2 is registered, this contract has 1` |
| The same version and another contract | Fails: `… registered with a different contract at the same version: raise VERSION, or give the type a new name` |

The command `dev` starts in the last two cases too: it replaces the registration and logs a warning
([dev](app.md#start-a-node-while-you-develop)). It does the same for a worker over HTTP. A node that you build yourself
does so with
`ActorSystem::builder(store).replace_contracts()`. Use that only on a store without data to keep and without other
nodes.

After a replace, only executors with the registered contract claim the type's turns. An older node finishes the turn
it runs, claims nothing more of the type and goes on with its other types. A worker over HTTP with the old contract
gets `contractMismatch` and leases nothing, of any of its types, until it restarts with the new code. Messages of the
type wait while no executor with the registered contract runs. So a changed type rolls out: start nodes with the new
code, then restart or stop the old ones, as in [changing a contract](../operations.md#changing-a-contract).

An older node still takes creates and sends of the type. It checks them by the registered contract, like a node without
the type, so it accepts a new message or a new field, and a node with the new code runs it
([roll out a changed type](../how-to/upgrading.md#roll-out-a-changed-type)).

- **A raise is a promise.** The new code reads every state and message that older versions of the type stored.
  Cicada does not compare schemas; [state samples](#state-samples) check that old states decode.
- **Bounds.** A version is 1 to 2147483647; one out of bounds fails the start. Going back to a lower version after a
  higher one ran is refused at the start.
- **`BASE_VERSION`** is the version of Cicada's own part of a type, such as a flow's journal. Leave it at 0: flows and
  container jobs set it for you.

### Register a contract without hosting

Call `register_contract(&contract_of::<A>()?)` on a handler-free system. An equal hash returns the stored definition
(`Registered`). A higher version or base version, with neither lower, replaces it (`Replaced { registered, previous }`).
Any other hash is a `Conflict`, whose `reason` names the rule, and replaces nothing. Creates and sends
can then wait for a worker to start.
This does not start a node or prove that a handler exists. [HTTP registration](http.md#register-a-type-over-http)
uses the same operation.

### Lease turns for an executor outside the node

Use [Worker](#run-actors-in-a-worker) for Rust actors. Custom executors use `lease_turns`, `renew_turn` and
`release_turn`, with the server’s TTL and claim limit. Each request names 1–100 types and their exact hashes and
claims 1–100 turns. A lease is identified by actor and epoch, not an authenticated owner.

Keep a monotonic deadline from request start: `request_time + ttl - min(ttl / 10, 1 s)`. Never run past it.
Stop work before releasing; **never release after the handler ended**. Dropping a returned lease does not release it.
Implementors must read the complete [lease protocol](../architecture.md#leases-outside-the-node).

### Complete a leased turn

`complete_turn` takes `TurnReport::Returned`, `Failed` or `Cancelled`. It makes one fenced commit attempt. The server may
not know the type's [retry policy](#retry), so a retryable `Failed` carries it as `default_retry`; a `Worker` does that.

| Result | Executor action |
| --- | --- |
| `Completed` | Finish observers with the acknowledged result |
| `Rejected(failure)` | Permanently replace the current report with that failure; submit it next |
| Store/transport uncertainty | Repeat the current report within the lease and completion budget |
| `LeaseLost` | Abandon; the earlier commit may have applied |

Never rerun a finished handler or restore effects after a rejection. The server checks storage limits
and that an actor that watches takes `Failed` and `Stopped`; the executor owns the other type checks and buffering.
Read [the protocol](../architecture.md#leases-outside-the-node) before implementing it.

### Run actors in a worker

`Worker::builder(source).host(actor).build()` runs unchanged actors through a `TurnSource`.
`ActorSystem` is an in-process source; `ActorClient` is an [HTTP source](http.md#run-a-worker-over-http).
Call `start()` to register and poll, `stop()` to drain, and observe `stopped()` for fatal errors. `stop()` gives running
turns the grace period and then cancels them. A turn that ignores cancellation is left behind after the cancel timeout.

Workers have no node row, retention sweep or claim limit of their own. A worker does get a row in the worker list
(`ActorSystem::workers`, `GET /workers`) from its lease requests: display only, written at most once per 10
s per serving system. The source grants TTLs and applies its claim limit. Concurrency includes in-flight lease requests.
A worker never closes or stops its source. Its `worker_id` selects the pins it may claim; use a stable id for pinned
work, independent of the server's node id. `WorkerConfig::label` and `WorkerConfig::app_version` show in that list, beside
the host name, the runtime and the concurrency that a worker [says about itself](http.md#say-what-the-worker-is).

### Configuration

Pass a `NodeConfig` to `.config(..)`, or use the [App flags](app.md#run-it-as-a-binary).

| Setting | Default | Meaning |
| --- | --- | --- |
| `node_id` | random | Claim owner, shown in running messages and `/health`; choose a stable, unique id for [pinned work](#pin-an-actor-to-an-executor). |
| `label` | `None` | Free text shown in the [node table](../operations.md#node-table) and [node-down alerts](actors.md#node-down-alerts). Not blank, no NUL, at most 200 Unicode scalar values; kept as given. An invalid label fails initialization/start. |
| `hostname` | `None` | The host name written to the node table, such as a container's stable name; `None` looks up the machine's own once when the node is built. Checked like `label`; read back with `ActorSystem::hostname()`. No app flag sets it. |
| `lease_ttl` | 30 s | A turn's lease; after expiry an eligible owner can claim it again. |
| `heartbeat_interval` | `lease_ttl / 3` | Lease renewal; must be in `(0, lease_ttl / 2]`. |
| `poll_interval` | 500 ms | Longest sleep of the dispatch loop (wake-ups usually come sooner: own sends, PostgreSQL `NOTIFY`). |
| `default_max_turn` | 15 min | Turn timeout (`failed("timeout")`) unless the type sets `MAX_TURN`. |
| `concurrency` | 16 | Turns running at once on this node. |
| `shutdown_grace_period` | 30 s | Running turns may finish on stop; then they are cancelled and their leases released. |
| `shutdown_cancel_timeout` | 5 s | How long a cancelled turn may take to end before it is left to its lease. |
| `sweep_interval` | 1 h | Deletion of expired outcomes: when the node starts, then once per interval. |
| `max_lost_claims` | `Some(5)` | The [claim limit](#claim-limit): a message with this many lost claims ends `failed` without running; `None` turns it off, `Some(0)` fails the start. Set one value on every node. |
Store retention defaults to 7 days and is also the deduplication window. SQLite has a 5 s busy timeout; PostgreSQL
has a pool of 20 and a 30 s transaction timeout. See [sizing and tuning](../operations.md).

To be told when a node row goes dead, host the optional [node-down monitor](actors.md#node-down-alerts).
It observes heartbeats; it neither moves pins nor changes who may claim work.

## Retry

A message runs once, and ends `failed` when its handler fails. To have it tried again, put a policy on the actor type:
you know whether its handler is safe to run twice, and then no sender has to think of it.

```rust
use std::time::Duration;
use cicada::prelude::*;

#[cicada::actor_ref(type = "mailer", message = MailerMsg)]
struct Mailer {
    list: String,
}

#[cicada::message]
enum MailerMsg {
    Welcome { to: String },
}

struct MailerActor;

impl Actor for MailerActor {
    type Ref = Mailer;
    type State = NoState;

    // Five runs at most: the first, then others after 1, 2, 4 and 8 seconds.
    fn retry() -> RetryPolicy {
        RetryPolicy::exponential(5, Duration::from_secs(1), Duration::from_secs(60))
    }

    async fn handle(&self, turn: &mut Turn<Self>, message: MailerMsg) -> HandlerResult {
        let MailerMsg::Welcome { to } = message;
        // The same id at every run, so that the mail service sends one mail.
        send_mail(&to, turn.message().id.as_str()).await
    }
}
# async fn send_mail(_to: &str, _key: &str) -> HandlerResult { Ok(()) }
```

The policy counts for every message without one of its own: from a node, a turn, HTTP or an operator, and for the
`Failed` and `Stopped` of a [watch](#watches). It is not part of the contract, so you can change it without a new
`VERSION`, and it holds at once for messages that already wait.

**A sender can say otherwise for one message**, with `SendOptions::retry` and `send_with(&target, message, options)`. Its
policy wins over the type's. `RetryPolicy::none()` asks for one run:

```rust
use std::time::Duration;
use cicada::prelude::*;

let once = SendOptions::new().retry(RetryPolicy::none());
// Four runs at most: the first, then others after 1, 2 and 4 seconds, and never more than 30 seconds apart.
let options = SendOptions::new().retry(RetryPolicy::exponential(4, Duration::from_secs(1), Duration::from_secs(30)));
```

The number of attempts includes the first run. `RetryPolicy::exponential(attempts, first, max)` doubles the pause each
time, up to `max`; `RetryPolicy::fixed(attempts, delay)` waits the same time before each retry. These three never fail:
they move a value out of range to the nearest allowed one, such as 0 attempts to 1. For a policy from settings that you
want to check, or a factor other than 2, use `RetryPolicy::new` with a `Backoff`: both return an error.

Retries discard the failed run’s buffered effects and keep the message id. A turn cut off at its maximum duration is
retried too. `turn.fail(..)` / `HandlerError::permanent(..)` veto retries. `error.context("charging order 7")` on a
`HandlerError` puts your text in front of its reason and keeps the rest, a veto included. Undecodable state/messages and
rejected commits are not retried. See [saga](../../examples/src/saga/) for sender policy and external-call idempotency.

`turn.message().retry` is the policy the sender attached: it is `None` for a message that follows its type. A handler
that must know whether this is its last run takes the type's policy then:

```rust
# use cicada::prelude::*;
# fn last_run<A: Actor>(turn: &Turn<A>) -> bool {
let message = turn.message();
let policy = message.retry.clone().unwrap_or_else(A::retry);
let last = !policy.retries_after(message.failures + 1);
# last
# }
```

`attempt` counts claims, `failures` counts failed runs rescheduled by policy, and `lost_claims` counts
[lost claims](#claim-limit).
A crash recovery does not consume a policy attempt. A stored policy that this version cannot read is ignored, with a
warning: the message then follows its type.

## Claim limit

After 5 lost claims by default, the next claimant commits `failed` without running the handler or consulting retry.
A lost claim is one replaced without a commit or release, or one whose lease ran out before an operator
[replaced the state](../operations.md#repair-the-state-of-an-actor) of the actor. It can come from a crash, an expired
lease or an uncertain commit; it may belong to work running beside the message that crashed the process.

Set `max_lost_claims` consistently across nodes; `None` disables it, `Some(0)` is invalid.
[Operations](../operations.md#the-claim-limit) covers diagnosis and recovery.

## Message persistence

`SendOptions::retention` sets separate `done` and `failed` rules; missing rules, cancelled and purged outcomes use
store retention. These policies affect visibility, while a minimal record preserves deduplication for the store window.

| Rule | Effect |
| --- | --- |
| `Keep::Remove` | Hide immediately and drop content |
| `Keep::keep_for(age)` | Keep readable for the positive duration |
| `Keep::last(count)` | Keep the newest 1–10,000 matching `Last` records per instance/outcome, within store retention |

`Retention::REMOVE_ON_DONE` is a useful shortcut. A started node sweeps expired outcomes at once, then every
`sweep_interval`. A sweep takes at most 5,000 outcomes in one transaction, oldest first, so other work goes on during a
long one. A node that stops leaves the rest to the next sweep.
A hidden outcome returns 404; resending its id within the dedup window still counts as a duplicate.

## Message causes

A send from a turn records its input message as `caused_by` (`causedBy` over HTTP). An operator retry records the
original message, and a `Stopped` notice the store writes records the message of the turn that stopped or deleted the
actor (or whose `watch_existing` found it absent); a send from outside an actor, a `Failed` notice and a stop from
outside a turn record none.
`GET /messages/{id}/caused` lists direct children; follow `causedBy` to walk toward the initiating message.
Availability follows outcome retention.

## Timers

Use a delayed self-send. Keep the returned message id in state, then `turn.cancel(&id)` to replace it atomically.
A generation number can reject obsolete timeouts. The complete [timer example](../../examples/src/timer.rs) tests this;
[cron](../../examples/src/cron.rs) arms the next tick in the same commit.
For scheduled delivery without a custom handler, use the [scheduler](actors.md#scheduler).

## Observers

Attach a `TurnObserver` with `.observe(..)`. `turn_started` returns an `ObservedTurn`; `turn_ended` is called only after
an acknowledged commit. Drop without an end means the node did not confirm a commit. Methods are synchronous and must
not block; panics are caught and logged.

Observers can add send headers, but cannot refuse a turn. Explicit message headers win; invalid or excess observer
headers are omitted. `add_header_for(Sends::Timers, ..)` targets delayed self-sends; `Sends::Others` targets the rest.

**Copy headers.** To carry a business work id, such as `work-id: jira:ABC-123`, through every message of a piece of
work, add `.observe(CopyHeaders::new(["work-id"])?)` (`cicada::observer::CopyHeaders`). It copies each
named header of a turn's message to every send of the turn, timers included, so the id follows replies, flows, timers
and the ready-made actors that send in that work's own turn, on nodes and on HTTP workers alike. Set the header on the
first message from outside with `SendOptions::new().header("work-id", ..)`. A send that sets the header keeps its own
value, and `CopyHeaders::new` refuses a name with a NUL or of more than 200 characters at the start. Only the turn's
message is copied from: a watch notification (`Failed`, `Stopped`) has no headers, so a watcher's sends lose them. The
permit pool, the placement pool and the job graph keep the headers of the request they answer in a later turn, so their
answers carry the requester's work id; a request without the header gets the value of the turn that
answers it. For actors that send on behalf of several items, see [where a work id belongs](design.md#design-protocols).

**A span per turn.** To put a work id on every log line of a turn, not only on its sends, an observer sets the
`tracing` span the handler runs in with `TurnStart::set_span`. The node, and an HTTP worker alike, runs
the handler's future inside it, so every `tracing` line of the handler and of the code it awaits carries the span's
fields. In `turn_started`, read the header from `turn.message().headers` and call
`turn.set_span(tracing::info_span!("turn", work_id = %work))`; the rustdoc of `TurnStart::set_span` has the whole
observer. Pair it with `CopyHeaders`, which carries the header on to the sends. A turn has one span: the last observer
that sets one wins, so build one span with all the fields you want. Only the handler runs in it: loading, the checks
of its effects and the commit do not, and the span ends when the handler returns or times out. A span the log filter
disables takes its fields off every line inside it, warnings included: an `info_span!` under `RUST_LOG=warn` gives
warnings without `work_id`. Make the span at the level of the lowest line that needs its fields, or use `error_span!`.
Spans from `turn_started` have no parent, so two observers' spans do not nest. The feature `otel` builds its spans
with the OpenTelemetry SDK, not `tracing`, and is not affected.

**A log line per turn.** `TurnLog` (`cicada::observer::TurnLog`) logs the turns under the target `cicada::turns`.
An [`App`](app.md#the-turn-log) has it by default. A node or a worker you build yourself adds it with
`.observe(TurnLog)`. At `info` you see only the turns that need a look:

- `turn failed, not retried: <reason>`, a warning;
- `turn failed, retried: <reason>`, with `retry`, when the next attempt is due;
- `turn cancelled`.

Every line carries `actor`, `msg` (the message type) and `id` (the message id). No payload or state is logged, but the
reason is the text of your error, so keep secrets out of it. `RUST_LOG=info,cicada::turns=debug` shows every turn: its
start, its end (`turn done`, with `took` in milliseconds and `sent`) and each send. The `sent` lines come after the end
line, and only for a committed turn. A turn that ends without a commit is a `debug` line too: every normal stop drops
the turns still running, and the node already logs a lost turn with its reason. `cicada::turns=off` drops the log.

`TurnLog` also runs each handler in the span `turn{actor msg}`, an `error_span`, so the handler's own lines carry the
actor and the message type. A turn keeps the last span set, so a host with a span observer of its own, such as the
work-id span above, adds that observer after `TurnLog`; in an `App` it always comes after. The rustdoc of `TurnLog`
lists every line and field.

### OpenTelemetry

Add `.observe(cicada::otel::ActorTelemetry::global())` and install the host’s SDK providers/exporters.
Use `current_trace_headers()` on sends from outside actors. Turns produce spans and the duration/lag metrics described
in [operations](../operations.md#telemetry).

Ordinary sends propagate the parent. Timers start new traces linked to their sending turn through `cicada-link-`
headers, so recurring work does not create an endless trace. Explicit parents win; links are best effort.

## Testing with `TestActors`

Use `#[tokio::test(start_paused = true)]` and enable tokio’s `test-util` feature. This example tests the reports actor
from [sync.rs](../../examples/src/sync.rs):

<!-- doctest
@@3
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() {
@@7
# }
-->
```rust
use cicada_examples::sync::{Reports, ReportsActor, ReportsMsg, ReportsState};
use cicada::test::TestActors;

let test = TestActors::builder().with(|node| node.host(ReportsActor)).build().await.unwrap();
let reports = Reports { tenant: "acme".into() };
test.create(&reports, &ReportsState::default()).await;
test.send(&reports, ReportsMsg::SyncFinished { imported: 5 }).await;
test.run_until_idle().await;
assert_eq!(test.state::<_, ReportsState>(&reports).await.runs, vec![5]);
assert!(test.failures().await.is_empty());
```

`advance_time_by(duration)` processes work along the virtual timeline. `pending`, `outcome`, `version` and `state_json`
inspect results. Nothing runs in the background. Dependencies should use `tokio::time` too. More than 10,000 turns
at one due time panic, as an actor is then most likely sending to itself without a delay.

Use `claim_and_abandon` to simulate a node crash; see the [runtime tests](../../crates/cicada-core/src/tests/).

To create, send to or watch actors of a type that another node hosts, register its contract without hosting it:
`TestActors::builder().register::<OrderActor>()`. No turn of that type runs on the test node, so its
messages stay pending; to run its turns, host it, or a [probe](#probes) of its ref, instead. The type is registered
after the hosted types, and a conflicting contract of the same name fails `build` with a `StartError` that names it.

### Wait in a test

Code under test may [wait for an outcome](#wait-for-an-outcome-or-a-state) itself. Move the time beside it, so that the
turns run:

<!-- doctest
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@16
# Ok(())
# }
-->
```rust
use std::time::Duration;

use cicada::store::OutcomeStatus;
use cicada_examples::sync::{Reports, ReportsActor, ReportsMsg, ReportsState};
use cicada::test::TestActors;

let test = TestActors::builder().with(|node| node.host(ReportsActor)).build().await?;
let reports = Reports { tenant: "acme".into() };
test.create(&reports, &ReportsState::default()).await;

let message = ReportsMsg::SyncFinished { imported: 5 };
let (outcome, _) = tokio::join!(
    test.system().send_and_wait(&reports, message, Duration::from_secs(5)),
    test.advance_time_by(Duration::from_secs(1)),
);
assert_eq!(outcome?.status, OutcomeStatus::Done);
```

### Projections in a test

Declare a [projection](#projections-lists-for-a-screen) on the test node as on any node.
`run_until_idle`, and so `advance_time_by`, runs a scan of each declared projection once the turns are idle, in the
test's task and without hints, until a scan writes no rows and completes nothing. Its count of turns does not count
rows. Then the rows hold the state the turns left. Here `RunsList` makes one row per sync run of the reports actor:

<!-- doctest
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# use cicada::HandlerError;
# use cicada::projection::{Projection, Rows, SourceActor};
# use cicada_examples::sync::{Reports, ReportsActor, ReportsMsg, ReportsState};
# use cicada::test::TestActors;
# struct RunsList;
# impl Projection for RunsList {
#     const NAME: &'static str = "sync-runs";
#     const VERSION: u32 = 1;
#     const FILTERS: &'static [&'static str] = &[];
#     type Row = i32;
#     fn sources(&self) -> &[&str] { &["reports"] }
#     async fn rows(&self, actor: &SourceActor) -> Result<Rows<i32>, HandlerError> {
#         let state: ReportsState = serde_json::from_value(actor.state.clone())?;
#         Ok(state.runs.iter().enumerate().fold(Rows::new(), |rows, (i, n)| rows.row(i.to_string(), i as i64, *n)))
#     }
# }
@@7
# Ok(())
# }
-->
```rust
let test = TestActors::builder().with(|node| node.host(ReportsActor).project(RunsList)).build().await?;
let reports = Reports { tenant: "acme".into() };
test.create(&reports, &ReportsState::default()).await;
test.send(&reports, ReportsMsg::SyncFinished { imported: 5 }).await;
test.run_until_idle().await;
let page = test.system().rows::<RunsList>().page().await?;
assert_eq!(page.items.iter().map(|item| item.row).collect::<Vec<_>>(), [5]);
```

An actor whose `rows` fails waits out its back-off on virtual time: `run_until_idle` returns with it failing (see
`projections()`), and `advance_time_by(Duration::from_secs(1))` after the fix writes its rows. See
`a_failing_actor_waits_out_its_back_off_on_virtual_time` in
[`crates/cicada-core/tests/projections.rs`](../../crates/cicada-core/tests/projections.rs).

### Probes

To test one actor without its real neighbours, host a `cicada::test::Probe` of the neighbour's ref in its place. It
records each message it receives and can answer with a reply chosen by a closure. This test, from
[reply.rs](../../examples/tests/reply.rs), prices the cart's lines with a pricing probe:

<!-- doctest
@@1
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@22
# Ok(())
# }
-->
```rust
use cicada::{ActorRef, NoState};
use cicada_examples::reply::{Cart, CartActor, CartMsg, CartState, Pricing, PricingMsg, PricingReply};
use cicada::test::{Probe, ProbeReply, TestActors};

let pricing = Probe::<Pricing>::replying(|r| {
    let PricingMsg::QuoteRequest { sku, quantity } = &r.message;
    Some(ProbeReply::to_sender(&PricingReply::Quote {
        sku: sku.clone(),
        quantity: *quantity,
        unit_price_cents: 125,
        total_cents: 125 * i64::from(*quantity),
    }))
});
let probe = pricing.clone();
let test = TestActors::builder().with(move |node| node.host(probe).host(CartActor)).build().await?;
let cart = Cart { id: "alice".into() };
test.create(&Pricing, &NoState {}).await;
test.create(&cart, &CartState::default()).await;
test.send(&cart, CartMsg::AddItem { sku: "apple".into(), quantity: 3 }).await;
test.run_until_idle().await;
let received = pricing.received();
assert_eq!(received[0].message, PricingMsg::QuoteRequest { sku: "apple".into(), quantity: 3 });
assert_eq!(received[0].from, Some(cart.address()?));
```

- **What it records.** `received()` lists one entry per message, in order of first arrival, with the decoded
  `message`, its `from` (`None` for a send from outside an actor), the instance `to` and the `correlation_id`. A
  message handled again because its turn did not commit keeps its one entry. Clones share the record, which lives in
  the test's memory, not in the store. Its state is any JSON, so the test keeps the real actor's `create` calls.
  A probe has no first state: also create it when the real type has [`create_on_send`](#create-an-actor).
- **How it answers.** `Probe::new()` only records. With `Probe::replying`, the closure returns `None` to send nothing,
  `ProbeReply::to_sender(&value)` to answer the sender, or `ProbeReply::to(address, &value)` to answer an address,
  such as the `to` of a `ReplyRoute::Actor` in the message. The reply carries the request's correlation id unless
  `.correlation_id(id)` sets one, and commits with the probe's turn.
- **A reply that cannot be sent** fails the probe's turn with a `HandlerError` that names the cause, seen in
  `test.failures()`: no sender for `to_sender`, a value that is not a message family, or a refused send (a type that
  is not registered or does not take the value, or a reply past the message limits). A reply to an actor that does not
  exist fails the turn too, at its commit, unless the type of that actor has [`create_on_send`](#create-an-actor). A
  reply whose type the target takes but whose fields do not fit still commits, and the target's turn then fails to
  decode it.

A probe answers with replies only; a refusal in a protocol is an ordinary reply, such as `QuoteRejected`. For a
neighbour whose turn must fail, time out or panic, write a fake `impl Actor` with the same `Ref`. A probe's contract
hash differs from the real type's, so use it in a test store only. A message that cannot be decoded as the ref's
family ends `failed` before any handler runs, and is not in `received()`.

### Contract snapshots

`cicada::test::assert_contracts_match("tests/contracts", &[contract_of::<A>()?])` checks for contract drift.
Missing snapshots are written; commit them. A changed contract must come with a raised
[version](#change-a-type):

| The contract changed and | The check |
| --- | --- |
| Its `VERSION` and base version stayed | Fails, also with `CICADA_UPDATE_CONTRACTS=true`, and writes nothing: raise `VERSION` to the next number, or give the type a new name |
| A number went down | Fails, also with `CICADA_UPDATE_CONTRACTS=true`, and names both pairs |
| A number went up and none down | Fails until you record the snapshot with `CICADA_UPDATE_CONTRACTS=true` |

A changed description, the doc comment of a type or a field, is no change of the contract: the check passes.
`CICADA_UPDATE_CONTRACTS=true` writes the new text into the snapshot.

Each failure lists what changed: the state schema, and the messages added, removed or changed. Review it before you
record the snapshot. An older snapshot without a version reads as version 1 and base version 0, so it needs no change.
`cicada::test::version_problem(old, new)` gives the same sentence for your own checks. A snapshot is the record of the
registered contract: never edit its `version` by hand. A changed hash also needs a
[contract deployment plan](../operations.md#changing-a-contract).

### State samples

`record_state_sample(dir, name, &state)` saves a shape once. `assert_state_decodes::<State>(dir)` checks every saved
shape with the runtime’s decoder. Keep samples from old versions. Decoding alone does not prove meaning: a renamed
field might silently use a default, so assert important values too.

## Examples

[Trace the examples visually](patterns.md): paged import, fan-out/fan-in, request/reply and durable flow replay.

Each implementation has tests in [examples/tests](../../examples/tests/). Open the source for a complete pattern:

| Task | Source |
| --- | --- |
| A first program: an actor, a flow with a sleep and a container, `dev` and tests | [quickstart.rs](../../examples/examples/quickstart.rs), [the tutorial](../tutorial.md) |
| Stateless singleton | [singleton.rs](../../examples/src/singleton.rs) |
| Replace a timeout | [timer.rs](../../examples/src/timer.rs) |
| Recurring work | [cron.rs](../../examples/src/cron.rs) |
| Request/reply | [reply](../../examples/src/reply/) |
| Saga with compensation | [saga](../../examples/src/saga/) |
| Durable steps | [steps.rs](../../examples/src/steps.rs) |
| Fan-out with children | [fanout.rs](../../examples/src/fanout.rs) |
| Instance registry | [registry.rs](../../examples/src/registry.rs) |
| Websocket session: a host follows durable output | [websocket_session.rs](../../examples/src/websocket_session.rs) |
| Process run pinned to its node: host-held child, slots, reconciliation | [pinned_process.rs](../../examples/src/pinned_process.rs), [demo host](../../examples/examples/pinned_process.rs) |
| Alert on-call when a node stops heartbeating | [node_down.rs](../../examples/src/node_down.rs) |
| Restart and redrive | [supervision.rs](../../examples/src/supervision.rs) |
| Shared rate | [rate_limit.rs](../../examples/src/rate_limit.rs) |
| Latest edit wins | [debounce.rs](../../examples/src/debounce.rs) |
| Bulk output | [batching.rs](../../examples/src/batching.rs) |
| Durable flow and sleep | [flow_onboarding.rs](../../examples/src/flow_onboarding.rs) |
| Flow approvals with deadlines; all-team sign-off and first quote | [flow_approval.rs](../../examples/src/flow_approval.rs) |
| Flow cancellation with resource cleanup | [flow_resources.rs](../../examples/src/flow_resources.rs) |
| Events starting flows | [flow_events.rs](../../examples/src/flow_events.rs) |
| Worker without database access | [remote_worker.rs](../../examples/src/remote_worker.rs) |
| Preserve dead letters during upgrade | [dead_letters_upgrade.rs](../../examples/src/dead_letters_upgrade.rs) |
| Paged import | [sync.rs](../../examples/src/sync.rs) |
