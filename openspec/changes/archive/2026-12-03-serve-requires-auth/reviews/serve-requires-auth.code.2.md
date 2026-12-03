---
id: serve-requires-auth.code.2
kind: code
change: serve-requires-auth
round: 2
base: 56600922976d056fc21d3a9e4da94b3a51590ab3
head: 1ec71fee26341fe030f5c9665049ddf41f69088e
built-by: claude-opus-5-5
previous: e3f9b6264eabb8ab403125cfa5e5f42f0c300d4a
requested: 2026-12-03T10:01:25+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done serve-requires-auth.code.2 <file>`.

## Note from the requester

Version: 0.30.0 (BREAKING)

Fix round 1 (claude-opus-5-5): the blocking finding of code review 1 is fixed. scripts/capture-tui.py runs the
sample's serve with --no-auth, and also clears SAMPLE_TOKENS next to API_TOKEN, so a SAMPLE_TOKENS in the user's shell
cannot meet --no-auth and stop serve with exit code 2. Only Python changed.
Checks: python3 -m unittest discover -s scripts -p 'test_*.py' 133 OK; a real capture
(python3 scripts/capture-tui.py <scratchpad>/tui.json after building cicada-sample-service and cicada-app with tui)
exited 0 and wrote the recording. Not rerun: Rust checks (no Rust changed since the full green run, E2E 77 passed).
