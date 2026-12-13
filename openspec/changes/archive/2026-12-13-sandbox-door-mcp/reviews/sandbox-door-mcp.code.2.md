---
id: sandbox-door-mcp.code.2
kind: code
change: sandbox-door-mcp
round: 2
base: 1230f812942322c58d44081506fa07751440d1a7
head: 245da83a39b1ede67a63c7dbe702e83107d3b210
built-by: claude-opus-5-5
previous: 12cc13adecb28875db26fe433cda720f616c6933
requested: 2026-12-13T01:50:57+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-mcp.code.2 <file>`.

## Note from the requester

Version: 0.37.0

Round 2, after round 1 passed with five notes, which the change loop sent to the builder as fixes because note 1 can
leak a credential to the agent. Head 245da83a on main 1230f812 (rebased; CHANGELOG.md conflicts resolved, keeping
both sides). Round 1 reviewed 1a695575..12cc13ad; the fix commits are 1e48b7d7 and 245da83a.

Builder's report, in short:
1. Every reqwest error goes through `without_url()` before it reaches the agent or the log; tests with `sk-secret-…`
   in URL paths, in-process and through the binary's stderr.
2. `brief`: the JSON-RPC error code shown as-is only when a whole number, else escaped and cut as the message; a test.
3. Calls under way when the 5 s stop grace ends are counted in that tool's `errors` and logged; a call whose client
   goes away is not an error; two tests.
4. A list task that panics is logged as a warning naming its server; no test (no clean way to make it panic).
5. The two doc comments rewrapped.
Beyond the notes: after the rebase the two paused-clock time-limit tests failed about 1 run in 30 (the paused clock
also jumps the pool's 90 s idle and the 10 s connect time-outs mid-connect). A hidden `Door::with_mcp_times(list,
call)`, built like `with_seam`, now sets 300 ms and 400 ms limits that the tests wait for in real time; the list test
again checks both servers asked at once; a unit test pins the defaults 30 s and 120 s; 60 runs in a row passed. This
departs from the design's "on virtual time".
Checks: fmt; clippy cicada-sandbox --all-targets --all-features -D warnings; `cargo test -p cicada-sandbox
--all-features` 244 passed; `--no-default-features` check; feature-builds; openspec validate.

From the change loop, for the reviewer: round 1's report said 254 passed for the same command and tests were added
since; check why the count fell (a test dropped or a target not run?). Judge the real-time tests' departure.
