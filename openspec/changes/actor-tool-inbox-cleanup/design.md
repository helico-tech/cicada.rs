# Design

Two notes of `sandbox-actor-tool`'s code review 1, in `ActorTools::call` and `ActorTools::wait`
(`crates/cicada-agents/src/actor_tools.rs`). Version: the unreleased one; nothing breaks.

## Decisions

1. **The inbox's setup runs on a task of its own.** `call` spawns one task (`tokio::spawn`, with a clone of the
   `ActorSystem`) that creates the inbox, sends it `expire` delayed by the limit plus ten minutes, and deletes it when
   that send is refused, as today; `call` awaits the task's handle. A dropped request (axum drops the handler's future
   when the door's connection closes, a node stopping drops it too) no longer stops the task between the create and
   the send. A task that panics answers the tool error of a setup that failed, with the panic logged. Only the setup
   is spawned: the send to the target and the wait stay on the request, so a dropped call sends nothing more and stops
   reading; its inbox ends at its expiry. Not taken: spawning the whole call, which would send to the target and read
   the inbox for up to 110 seconds for nobody; sending `expire` before the create, which a send to an absent actor
   refuses; an inbox that schedules its own end in a first turn, which needs a message to have a turn at all.

2. **A read that failed says so.** `wait` keeps whether its last read of the inbox failed (the store's error, or a
   state it cannot decode). At the limit, a call whose last read failed answers `the tool <tool> could not read its
   call's inbox; see the node's log`, as a lost inbox and a failed setup point to the log; a call whose last read
   succeeded without a reply keeps `no answer came within N seconds`. The first failure is still logged once, as a
   warning. Not taken: failing at the first failed read, which turns a passing store hiccup into a lost answer.

## Tests

`TestActors` on virtual time in `crates/cicada-agents/tests/actor_tools.rs`: a call whose future is dropped after its
inbox is created and before its expiry is sent (polled to that point and dropped; a store or system wrapper that holds
the send if a single poll does not stop there) leaves an inbox that is gone after the limit and ten minutes; a call
whose inbox reads fail up to the limit answers the new text; a silent target keeps the old text.

## Breakage

None: no public API, wire format or contract changes. Handoff: none needed beyond a changelog `Fixed` entry; the
agents guide's tool-error wording if it quotes the timeout text.
