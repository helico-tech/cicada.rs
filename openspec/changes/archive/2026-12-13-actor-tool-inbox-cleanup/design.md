# Design

Two notes of `sandbox-actor-tool`'s code review 1, in `ActorTools::call` and `ActorTools::wait`
(`crates/cicada-agents/src/actor_tools.rs`). Version: the unreleased one; nothing breaks.

## Decisions

1. **The inbox's setup runs on a task of its own.** `call` spawns one task (`tokio::spawn`, with a clone of the
   `ActorSystem`) that creates the inbox, sends it `expire` delayed by the limit plus ten minutes, and deletes it when
   that send is refused, as today; `call` awaits the task's handle. A dropped request (axum drops the handler's future
   when the door's connection closes) no longer stops the task between the create and the send. A node that stops ends
   the task with its runtime, and a crash between the create and the send still leaves an inbox for good: that gap
   stays, named in the rustdoc (round 1, note 2 and Q1, decided in the loop). A task that panics or is cancelled answers
   `the tool <tool> could not create its inbox; see the node's log`, with the cause logged (note 5). Only the setup is
   spawned: the send to the target and the wait stay on the request, so a dropped call sends nothing more and stops
   reading; its inbox ends at its expiry. Not taken: spawning the whole call, which would send to the target and read
   the inbox for up to 110 seconds for nobody; sending `expire` before the create, which a send to an absent actor
   refuses; an inbox that schedules its own end in a first turn, which needs a message to have a turn at all.

2. **A read that failed says so.** `wait` keeps whether its last read of the inbox failed (the store's error, or a
   state it cannot decode). At the limit, a call whose last read failed answers `the tool <tool> could not read its
   call's inbox; see the node's log`, as a lost inbox and a failed setup point to the log; a call whose last read
   succeeded without a reply keeps `no answer came within N seconds`. The first failure is still logged once, as a
   warning. Not taken: failing at the first failed read, which turns a passing store hiccup into a lost answer.

## Tests

`TestActors` on virtual time in `crates/cicada-agents/tests/actor_tools.rs`: a call polled once and dropped leaves no
inbox after the limit and ten minutes. The memory store answers at once, so a single poll of today's `call` likely
runs the whole setup, and no wrapper can hold the send from `tests/` (`ActorTools` takes a concrete `ActorSystem`; the
`Backend` trait is private, ADR 0018): the test checks the new code, and need not fail before it (note 1). A stand-in
`cicada.tool-inbox` type, as `NoExpiryInbox` is, writes a state that does not decode: the call answers the new text at
its limit; a silent target keeps the old text.

## Breakage

None: no public API, wire format or contract changes. `ActorTools` is new in the unreleased 0.37.0, so its `Added`
entry is amended where it quotes the timeout text; no `Fixed` entry (note 3). The rustdoc paragraph "A call." of
`ActorTools` names the new text and the crash gap. Handoff: the new error text joins the list of errors in
`sandbox-actor-tool`'s handoff for the agents guide's `ActorTools` section, not yet written (note 4).

Changelog, decided in the loop: 0.37.0 was released before this change was built, so its `Added` entry could not be
amended; a `Fixed` section of 0.37.1 took its place.

## Design review

Round 1 (`actor-tool-inbox-cleanup.design.1`, ready for tasks): notes taken: the drop test checks the new code only,
a crash between the create and the expiry named as a gap (Q1, decided in the loop), the `Added` entry amended, the
error text in the handoff and the rustdoc, one text for a panicked or cancelled setup.
