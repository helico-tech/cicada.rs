---
id: sandbox-egress-run.code.1
kind: code
change: sandbox-egress-run
round: 1
base: 6c6c145df1c39afe476fbd00a809959feedf4f53
head: fb6acd463821d9d728a917594424530918c9d331
built-by: claude-opus-5-5
requested: 2026-12-13T00:32:38+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-egress-run.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Builder claude-opus-5-5, head fb6acd463821d9d728a917594424530918c9d331 on main 6c6c145d (main has since moved only in
openspec/changes/).

Tasks: all 5. 1 the recording (recording.md): Claude Code 2.1.346 against the builder's own listener on an internal
Docker network, no key. With the four proxy variables and NO_PROXY=localhost,door its LLM calls reached the door in
origin form with no Proxy-Authorization; WebFetch asked CONNECT example.test:443 with run:<token>; with
skipWebFetchPreflight no api.anthropic.com call, without it CONNECT api.anthropic.com:443 and the page refused;
without NO_PROXY the LLM calls went to the proxy in absolute form. 2-5 done.

Checks: fmt; clippy --workspace --all-targets -D warnings and cicada-agents, cicada-sandbox --all-features; cargo test
--workspace with PostgreSQL 5144 passed; feature-builds.sh; openspec validate --strict; E2E AgentRunDockerTest 9
passed including the new a_runs_egress_passes_a_listed_host_only. No gate. Snapshots test.agent-run and
test.agent-run.door (version 4, unreleased) deleted and recorded again; AGENTS_VERSION stays 3.

Departures and choices: a command run with a door (only from a hand-written run file today) gets the proxy variables
too (decision 3 says every run with a door). A host policy's profile on a command spec is left in place, unchecked,
never used. Two existing tests changed with the design: a command spec with a profile is now refused egress.harness,
before trifecta. The fake claude image installs curl through apt (its build needs network). The changelog's "not
given to the door yet" sentences in the unreleased 0.37.0 section removed.

Breaking: none against 0.36.x; an agent image older than 0.37.0 gets no proxy variables. Docs: handed off, no
blockers (agents guide, operations; replaces the earlier bullet on command runs with a profile).

Also check: tasks.md asked the E2E's door-usage check to print the door actor's state when it fails.
