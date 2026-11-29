# Docs handoff for reply-best-effort

Version: 0.28.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

No behaviour changed. A reply sent with `ReplyRoute::send` commits with the replying turn, and its recipient must exist
at commit (G2), so a reply to a caller that was deleted makes the whole turn fail with the cause `commit`: the work of
that turn (a recorded result, a released permit) is lost with it, and the message is retried by no one. The documented
answer is a self-message: the turn that does the work saves its result and sends itself a message that carries the
route and the value; that message's turn sends the reply. A gone caller then fails only that message (cause `commit`,
visible in the outcomes and to watchers of the target), and the target's own work stays committed. The permit pool's
`Notify` and `flow-request-target` already work this way.

The rustdoc of `ReplyRoute::send` (`crates/cicada-actors/src/reply.rs`) now says so in one sentence. Three tests in
`crates/cicada-actors/tests/reply_route.rs` prove it:

- `a_reply_from_a_self_message_to_a_gone_caller_fails_only_that_message`: `Done` commits, the self-message `SendReply`
  fails with cause `commit` after one attempt, and a later `Ping` is handled.
- `a_reply_from_a_self_message_reaches_a_present_caller_with_the_routes_correlation_id`.
- `a_reply_in_the_working_turn_to_a_gone_caller_fails_that_turn_and_its_work`: the contrast; nothing of `Done`
  commits.

## 1. Replies to a caller that may be gone

**Where.** `docs/guide/actors.md`, `Requests and reply waits`: after the paragraph on `ReplyRoute` that ends with
`a reply value without a message type tag is TurnError::Invalid`.
**Text.** A reply commits with the target's turn, and its recipient must exist at commit. When the caller may be gone
by then (deleted, or a session that ended), do not reply in the turn that does the work: save the result and send
yourself a message that carries the route, and reply from that message's turn. A missing caller then fails only that
message, with the cause `commit`, which its outcome and the target's watchers show; the work stays committed. A short
example, cut from the test actor `TaskActor` in `crates/cicada-actors/tests/reply_route.rs`:

```rust
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum TaskMsg {
    Done,
    SendReply { reply: ReplyRoute<JobReply>, size: u32 },
}

// in `handle`:
TaskMsg::Done => {
    let reply = turn.state_mut().reply.take().expect("the request was saved");
    turn.state_mut().done = true;
    turn.send_self(TaskMsg::SendReply { reply, size: 7 })?;
}
TaskMsg::SendReply { reply, size } => {
    reply.send(turn, &JobReply::Finished { size }).await?;
}
```

If the guide wants it compiled, it can become a doctest of `ActorsGuideDoctests`; the test file above is the source.
**Caveats.** The reply goes out one turn later. The failed `SendReply` is an ordinary failed message, tried once:
a rejected commit is not tried again, so a caller that comes back later does not get that reply. This is not a send that drops itself: every send of a turn still commits together
or not at all.

## 2. The design rule

**Where.** `docs/guide/design.md`, `Ports and fakes`, after the paragraph on `ReplyRoute<PortReply>`; or a row of the
table in `Recognize design mistakes`.
**Text.** As a table row: Mistake `Reply in the working turn`; Symptom `A caller that is gone rejects the commit, and
the target loses its work or holds a permit`; Correction `Reply from a self-message's turn, so only that message
fails`. Or one sentence in `Ports and fakes`: a target whose callers can disappear replies from a self-message's turn,
so a missing caller fails only that message and never the work (actors guide, `Requests and reply waits`).
**Caveats.** As in 1.

## Blocking

None.

## Status

`cargo test -p cicada-actors --test reply_route` (7 passed), `cargo test -p cicada-actors --doc` (48 and 7 passed),
`cargo test -p cicada-examples --test docs` (11 passed), `cargo fmt --all --check`, `cargo clippy -p cicada-actors
--all-targets --all-features -- -D warnings`, `cargo test -p cicada-actors --all-features` (821 passed, 0 failed) and
`openspec validate reply-best-effort --strict` pass. All prose above is proposed; none is written yet.

## From code review 1

- In the guide example, avoid `.expect(...)` in a handler (a missing route would fail the turn); show `if let Some(..)`
  or a handler error, and add one line about the turn that first saves the route.
