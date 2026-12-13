# Docs handoff for actor-tool-inbox-cleanup

Version: 0.37.1, unreleased. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

Two fixes in `ActorTools` (`crates/cicada-agents/src/actor_tools.rs`); no public item, wire format or contract
changes.

- **A dropped request.** A call creates its inbox and sends it `expire` on a task of its own, which the call waits for.
  A request dropped in between (the door's connection closes) no longer leaves the inbox for good: it still gets its
  expiry and stops itself after the limit and ten minutes, and the target gets nothing. A node that stops or crashes
  between the create and the `expire` still leaves the inbox for good. A setup task that panics answers
  `the tool <tool> could not create its inbox; see the node's log`, the same text as a failed create.
- **A failed read.** When the last read of the inbox before the limit failed (the store's error, or a state that does
  not decode), the tool error is now `the tool <tool> could not read its call's inbox; see the node's log` instead of
  `no answer came within N seconds`. The first failed read is logged as a warning. A target that did not answer keeps
  `no answer came within N seconds`.

Proven by `crates/cicada-agents/tests/actor_tools.rs`:
`a_call_dropped_after_one_poll_leaves_no_inbox_after_its_expiry` and
`an_inbox_that_cannot_be_read_says_so_at_the_limit`. The rustdoc of `ActorTools` ("A call." and "The inbox's life.")
names both texts and the crash gap.

Changelog: 0.37.0, which brought `ActorTools`, was released before this change was built, so its `Added` entry can no
longer be amended. On the change loop's word this overrides the design's Breakage line and task 3: the change opens
`## 0.37.1 — unreleased` with a `Fixed` entry for both behaviours instead.

## 1. The errors of an actor tool

**Where.** `docs/guide/agents.md`, the `ActorTools` subsection (planned as `An actor as a tool` in item 1 of
`openspec/changes/archive/2026-12-13-sandbox-actor-tool/docs-handoff.md`, not written yet), as a short list of the
errors a call can answer.
**Text.** The errors a call of an actor tool can answer (`lookup` stands for the tool's name):
- the target's own error reply, with its text, such as `no such order`;
- whatever `ToolError` the tool's closure returns, as it is; nothing is sent;
- `the app has no tool "other"`, for a name the provider does not have;
- `no answer came within 30 seconds` (the tool's limit): the inbox was read and had no reply in time;
- `the tool lookup could not read its call's inbox; see the node's log` (new): the limit passed while the last read
  of the inbox failed (the store failed, or the inbox's state did not decode). The target may have answered; the
  node's log has the cause;
- `the tool lookup could not create its inbox; see the node's log`: the create failed, or (new) the setup task
  panicked;
- `the tool lookup could not start its call; see the node's log`: the inbox's `expire` could not be sent, so the
  inbox was deleted;
- `the tool lookup could not send its message to shop.order-desk/desk; see the node's log`: the send to the target
  failed;
- `the tool lookup lost its call's inbox; see the node's log`: the inbox was gone before its reply.

**Caveats.**
- `no answer came within 30 seconds` now means that the inbox was read and had no reply: the target did not answer in
  time.
- When the door's connection closes during a call, the call stops: nothing more is sent to the target, and the inbox
  stops itself at its expiry. Only a node that stops or crashes between creating the inbox and sending its `expire`
  leaves an inbox for good; an operator can delete such a `cicada.tool-inbox/<key>` by hand.

## Blocking

None.

## Status

Proposed text only; none is written. Ran, all passing: `cargo fmt --all --check`; `cargo clippy -p cicada-agents
--all-targets --all-features -- -D warnings`; `cargo test -p cicada-agents --all-features` (231 passed, 0 failed);
`RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`; `bash scripts/ci/feature-builds.sh`; `openspec
validate actor-tool-inbox-cleanup --strict`; for the version, `CICADA_UPDATE_OPENAPI=true cargo test -p cicada-axum
--test openapi` (16 passed) and `cargo test -p cicada-examples --test skill` (18 passed). No E2E class is affected;
Docker was not run.
