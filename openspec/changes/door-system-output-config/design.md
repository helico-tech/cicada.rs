# Design

The door's `check_message` (`crates/cicada-sandbox/src/door/rules.rs`) allows the keys `MESSAGE_KEYS`, `role` and
`content`. Claude Code 2.1.346 adds `output_config` to its `system` messages, the environment and the deferred tool
list, on every request (the first recording: 113 of 171 `system` messages, each `{"effort": "medium"}`), as the API's
mid-conversation effort change allows. Version: 0.38.1, `Release: now`; no contract or wire format of Cicada changes.

## Decisions

1. **What passes.** A `system` message may hold `output_config`, an object whose only key is `effort`, a string. The
   level is not checked against a list: the API checks it, and a level a later Claude Code sends must not end runs.
   Anything else stays refused with `message`, naming the key: `output_config` on a `user` or `assistant` message, one
   that is not an object, one with another key (such as `format` or `task_budget`), an `effort` that is not a string.
   Not taken: letting any `output_config` through as is (the door checks what it forwards; an unknown key could change
   what a run costs or does); a check of the level's value.

2. **Checked against the recording.** The builder runs the door's request check over every request body the first
   recording kept (`/private/tmp/claude-501/s/382925752517/scratchpad/door-recording/`, outside the repository; its
   raw records hold Claude Code's system prompt and stay there) with the betas and server tools of the recording's
   runs, and reports each refusal left. One of the same kind (a message or top-level key the recording shows) is fixed
   in this change; another kind becomes its own change, first in the line. Committed: tests with invented texts only.

3. **Tests.** In the door's unit tests: a request in Claude Code's shape, its `system` messages holding `output_config`,
   passes; each refused form of decision 1 answers 403 naming the key. The spec's scenario "A request as Claude Code
   sends it" gains the `output_config`.

## Breakage

None for hosts: runs that failed now pass. The door image's tag moves with the release. Handoff: the guide's line on
what the door lets through, if it lists message keys; `recording.md` of `sandbox-door` stays as archived (its
correction is in this change's proposal).
