# Design

The door's `check_message` (`crates/cicada-sandbox/src/door/rules.rs`) allows the keys `MESSAGE_KEYS`, `role` and
`content`. Claude Code 2.1.346 adds `output_config` to its `system` messages, the environment and the deferred tool
list, on every request (the first recording: 113 of 171 `system` messages, each `{"effort": "medium"}`), as the API's
mid-conversation effort change allows. Version: 0.38.1, `Release: now`; no contract or wire format of Cicada changes.

## Decisions

1. **What passes.** A `system` message may hold `output_config`, an object whose only key is `effort`, a string, or
   empty (`{}`). It is safe: effort changes how many tokens a turn uses, not the price of a token, and the door counts
   the usage and the request's `max_tokens` caps it (round 1, note 1). The level is not checked against a list: the API
   checks it, and a level a later Claude Code sends, or `run-effort`'s `high`, `xhigh` and `max`, must not end runs.
   Anything else stays refused with `message`, naming `output_config`: `output_config` on a `user` or `assistant`
   message, one that is not an object, one with another key (such as `format` or `task_budget`), an `effort` that is not
   a string. Not taken: letting any `output_config` through as is (the door checks what it forwards; an unknown key
   could change what a run costs or does); a check of the level's value.

2. **Checked against the recording.** The builder runs the door's request check over every request body the first
   recording kept (`/private/tmp/claude-501/s/382925752517/scratchpad/door-recording/`, outside the repository; its
   raw records hold Claude Code's system prompt and stay there) with the betas and server tools of the recording's
   runs, and reports each refusal left. This is the first task: any refusal other than a `system` message's
   `output_config` stops the build and goes to the change loop, which adds its rule to decision 1 and the spec in a
   short second round, and the build goes on in this change; the builder widens nothing on its own (round 1, B1). The
   recording ran against a fake upstream, so it holds no block only a real answer carries; `sandbox-real-run`'s runs
   check those. Without the recording (the scratch folder cleared), the build goes on without this step and says so.
   Committed: tests with invented texts only.

3. **Tests.** In the door's unit tests: a request in Claude Code's shape, its `system` messages holding `output_config`,
   passes; each refused form of decision 1 answers 403 naming `output_config`. The spec's scenarios "A message with
   another key" (which now excepts a `system` message's `output_config`) and "A request as Claude Code sends it" (its
   `system` message holds `output_config`) say so (B2).

## Breakage

None for hosts: runs that failed now pass. The door image's tag moves with the release. Handoff: the guide's list of
message keys in `docs/guide/agents.md` (about line 757, note 5); `recording.md` of `sandbox-door` stays as archived (its
correction is in this change's proposal).

## Design review

Round 1 (`door-system-output-config.design.1`, not yet; the rule judged right and safe): B1 the replay is the first
task and stops on another refusal; B2 the spec's two scenarios match the rule. Notes taken: why effort is safe, the
403 names `output_config`, `{}` passes, what the recording cannot show, the guide's line. Note 4, the top-level
`output_config` forwarded unchecked, is a line in `run-effort`. No second round: the fixes are the reviewer's own.
