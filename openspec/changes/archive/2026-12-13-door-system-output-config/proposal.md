# Proposal

## Why

Every real Claude Code run through the door fails at its first request (found by `sandbox-real-run` on 2026-12-13):
Claude Code 2.1.346 sends `system` messages with `output_config` (`{"effort": "medium"}`), and the door allows only
`role` and `content` on a message, so it answers 403 and Claude Code reports `authentication_failed`. The first
recording held the key (113 such messages) and its summary missed it; the tests use a fake `claude`. Factory is moving
its runs onto the agent run now.

## What Changes

- The door lets a `system` message's `output_config` through when it holds only `effort`, a string; any other
  `output_config` on a message stays refused.
- The door's check runs over every request body the first recording kept, outside the repository, so any other
  request shape it saw that the door refuses is found before landing; shapes only a real answer brings are left to
  `sandbox-real-run`.

## Lane

Release: now

## Order

After `door-outputs-end`.

## Impact

Crates: cicada-sandbox.
