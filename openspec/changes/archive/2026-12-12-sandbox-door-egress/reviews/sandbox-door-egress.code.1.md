---
id: sandbox-door-egress.code.1
kind: code
change: sandbox-door-egress
round: 1
base: 1a6296fa7783c29590b143639db5cc56b188aca5
head: 1354ee2d08545543951862086c2dfd195d666c7c
built-by: claude-opus-5-5
requested: 2026-12-12T23:34:26+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-egress.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Builder claude-opus-5-5, head 1354ee2d08545543951862086c2dfd195d666c7c, 3 commits on main 1a6296fa.

Tasks: all 5. 1 EgressHost and DoorFile.egress in src/door/egress.rs; EgressHost::check and matches build without
the feature door. 2-4 the proxy in src/door/proxy.rs; server.rs sends CONNECT and absolute-form requests to it;
DoorUsage gains egress: Option<EgressUsage> with a serde default, its existing fields unchanged (sandbox-door-usage
builds at the same time in cicada-agents and reads DoorUsage). 5 changelog, summary sentence, docs-handoff.md.

Checks: fmt; clippy -p cicada-sandbox --all-targets --all-features -D warnings; cargo test -p cicada-sandbox
--all-features 214 passed (11 in the new tests/egress.rs, which passed 25 repeated runs); cargo check -p
cicada-sandbox --no-default-features; feature-builds.sh; openspec validate --strict; cargo check -p cicada-agents
--all-targets; cargo doc -D warnings. By hand: the real binary with curl, example.com 200, a wrong token, an
unlisted host and http:// refused, usage.json counts right. No gate, no E2E (Docker comes with sandbox-egress-run).

Choices the design left open (the loop accepts them unless the review finds a problem):
- Any connection failure, a refused connection included, answers 504. The 10 seconds cover resolving, and
  separately all connection attempts together.
- refusedHosts lists names only for egressHost and egressPrivate refusals.
- A CONNECT after the stop gets 503, counted under the existing stopping rule.
- The door's stop also waits its 5-second grace for open tunnels, then cuts them.
- Names in the config may use upper case; they are compared in lower case.

Breaking: none (new fields with defaults, both files format 1). Docs: handed off, no blockers.
