---
id: sandbox-door-llm.code.2
kind: code
change: sandbox-door-llm
round: 2
base: b92653c798cd9b7d8cc6b59513025886daa49b98
head: fecbee2c2e92dcf3b8fd6a83edf6ca483b317c77
built-by: claude-opus-5-5
previous: 5d5976e54016a36264ad846d8ec1147838ada4e5
requested: 2026-12-12T23:16:16+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-llm.code.2 <file>`.

## Note from the requester

Version: 0.37.0

Round 2: head fecbee2c2e92dcf3b8fd6a83edf6ca483b317c77, rebased on main b92653c7 (main moved only in openspec/changes/).
All round 1 fixes in one commit on top.

Blocking, docs-handoff.md: a. new item 1 for docs/guide/agents.md:14-16 (what works now, what comes: the usage in the
end, server tools and egress; no real-API run recorded yet). b. the Behaviour bullet and the operations item (now 3)
name both ends: a door that stopped on its own ends failed (door) with its code, kind, message and log tail
(RunEnd::with_door); a door still starting or unreachable at the wait's limit ends failed (runnerFailed) with the
runner's message and no door log tail, the door's container removed with the run.

Notes: 1. the four long lines rewrapped, and two more found by the rewrap (an old run.rs line, the rest of the
container.rs paragraph). 2. `prepare` takes the wait's limit as an argument (run passes the fixed 5 minutes; no
setting in the binary); the stderr line from a new helper door_not_ready(limit, stderr); new unit test
a_door_that_never_answers_fails_the_runner_at_the_limit in crates/cicada-sandbox/src/runner.rs (600 ms limit, refused
port: runnerFailed, exit 6, the cause as its message; and the helper's stderr line). 3. proposal.md: ANTHROPIC_API_KEY,
with ANTHROPIC_AUTH_TOKEN and CLAUDE_CODE_OAUTH_TOKEN removed. 4. handoff item 5: the closing sentence becomes "No
transcript store yet".

Checks after the rebase: fmt; clippy -p cicada-sandbox -p cicada-agents --all-targets --all-features -D warnings;
cargo test -p cicada-sandbox --all-features (72 unit tests and every other target); cargo test -p cicada-agents
--all-features; cargo test -p cicada-examples --test docs 11; openspec validate --strict. Not rerun: E2E and cargo test
--workspace.

Please keep this round short: check the fix commit (git diff 5d5976e5..fecbee2c, minus the rebase) against round 1's
findings.
