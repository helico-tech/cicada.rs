---
id: sandbox-egress-run.code.2
kind: code
change: sandbox-egress-run
round: 2
base: 190b2342d71741f4cbe863ef335449e1d231f5a4
head: d7b183db66e5fe6e33c74ab1bd64c456cc2098a1
built-by: claude-opus-5-5
previous: fb6acd463821d9d728a917594424530918c9d331
requested: 2026-12-13T00:44:46+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-egress-run.code.2 <file>`.

## Note from the requester

Version: 0.37.0

Round 2: head d7b183db66e5fe6e33c74ab1bd64c456cc2098a1, rebased on main (moved only in openspec/changes/). Previous head fb6acd46.

Blocking: proxy_env in crates/cicada-sandbox/src/runner.rs sets NO_PROXY and no_proxy to the same list: the image's
NO_PROXY entries, then its no_proxy entries, trimmed, duplicates and empty entries dropped; then localhost, 127.0.0.1
and ::1 when missing (a decision of the loop, taking round 1's first note now); then the door's host when missing.
Tests: unit test both_names_get_the_merged_list_with_loopback_and_the_door (only NO_PROXY, only no_proxy, both
overlapping with empty entries, neither); tests/runner.rs both_no_proxy_names_get_the_images_lists_merged (the same
four through the binary); a_run_with_a_door_points_the_program_at_its_proxy updated. Recorded in design decision 3,
the sandbox-runner spec's requirement and scenario, the changelog and the handoff.

Notes: 1. usage.rs a_newer_doors_unknown_fields_pass (unknown fields at the top, in a model, in egress). 2. door.rs:99
rewrapped (and links RunEnd::egress), and a long runner.rs module-doc line. 3. AgentRun docs name DoorRequest::egress
and RunEnd::egress. 4. e2e/README.md covers the new step, the server container and the apt mirror; changelog and
handoff too. 5. handoff caveat: Node's fetch ignores HTTPS_PROXY unless NODE_USE_ENV_PROXY=1.

E2E code changed: the new step expects localhost,127.0.0.1,::1,door for both names.

Checks: fmt; clippy -p cicada-sandbox -p cicada-agents -p cicada-e2e --all-targets --all-features -D warnings; cargo
test -p cicada-sandbox -p cicada-agents --all-features 374 passed; cargo test -p cicada-examples --test docs 11;
openspec validate --strict; CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest 9 passed. The handoff's Status does not
name this E2E run.

Please keep this round short: check the fix commits since fb6acd46 (minus the rebase) against round 1's findings.
