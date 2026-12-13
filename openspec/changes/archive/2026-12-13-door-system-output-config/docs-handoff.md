# Docs handoff for door-system-output-config

Version: 0.38.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The door lets Claude Code's `system` messages through again. Claude Code 2.1.346 adds `output_config`
(`{"effort": "medium"}`) to its `role: "system"` messages on every request; the door allowed only `role` and `content`
on a message, so it answered 403 and every real Claude Code run failed at its first request with
`authentication_failed` (since 0.37.0).

- A `system` message may now hold `output_config` whose only key is `effort`, a string, or that is empty (`{}`). The
  level is not checked against a list: the API checks it.
- Any other `output_config` on a message stays refused with the rule `message`, its 403 naming `output_config`: on a
  `user` or `assistant` message, one that is not an object, one with another key (`format`, `task_budget`), an
  `effort` that is not a string.
- The top-level `output_config` is unchanged (forwarded as before).
- No public item, contract or wire format of Cicada changes. Rustdoc of the private `check_message` only.

Tests: `a_request_as_claude_code_sends_it_passes_whole` (its `system` message now holds `output_config`),
`a_system_messages_effort_or_empty_output_config_passes` and `another_output_config_on_a_message_is_refused_naming_it`
in `crates/cicada-sandbox/tests/door.rs`.

## 1. The door's message keys

**Where.** `docs/guide/agents.md`, the door's list of what passes (the bullet `The body:`, about line 757: "a message
key other than `role` and `content` or a role other than `user`, `assistant` and `system`").
**Text.** "a message key other than `role` and `content` (a `system` message may also hold `output_config` with only a
string `effort`, as Claude Code sends to change the effort mid-conversation; any other `output_config` on a message is
refused naming it) or a role other than `user`, `assistant` and `system`".
**Caveats.** Effort changes how many tokens a turn uses, which the door counts and `max_tokens` caps, not the price of
a token. Hosts on 0.37.0 to 0.38.0 that run Claude Code through the door must move to 0.38.1 and its door image; there
is no workaround in the catalog.

## 2. Upgrade note

**Where.** `docs/how-to/upgrading.md`, a heading for 0.38.1 if the guide keeps one per patch.
**Text.** "Point the catalog's `llm.image` at the door image of 0.38.1: with an older door every Claude Code run fails
at its first request (`authentication_failed`). Nothing else changes."
**Caveats.** None.

## Blocking

None.

## Status

All proposed text; no protected file edited. Checks: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets
-- -D warnings` and `cargo clippy -p cicada-sandbox --all-targets --all-features -- -D warnings`; `cargo test -p
cicada-sandbox --all-features` (all pass, `tests/door.rs` 59); `cargo doc -p cicada-sandbox --no-deps` with `-D
warnings`; `openspec validate door-system-output-config --strict`; `cargo test -p cicada-examples --test skill` (18);
E2E `AgentRunDockerTest` 12 passed. The replay of the recorded requests ran outside the repository.
