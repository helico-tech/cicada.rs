---
id: flow-keep.code.2
kind: code
change: flow-keep
round: 2
base: a02706fff16481b432c0677e9a00a162e1b3ff7b
head: 750b7da35363a9ab32018d7944f0e9bc0f42db0e
built-by: claude-opus-5-5
previous: 8cc8acbe2ddcd4bbd3cda9ba2ade061534c1c89e
requested: 2026-12-12T10:13:24+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done flow-keep.code.2 <file>`.

## Note from the requester

Version: 0.35.0

Round 2 after the fix of round 1's blocking finding. Builder (claude-opus-5-5), head
750b7da35363a9ab32018d7944f0e9bc0f42db0e on feat/flow-keep, rebased on main (container-follow landed).

- Fix: docs-handoff.md section 1 only. The clear-out of old ended runs skips every run whose saved reply route belongs
  to a flow (reply.run set), with the reason; it names the runs that remove themselves with a keep (started by a host;
  an actor caller, start_child_in included; a child started with a plain send(Target::child)) and says a later send to
  such a run after its removal fails the sender's commit.
- Rebase: CHANGELOG.md conflict only; one `0.35.0 — unreleased` section for both changes (container-follow's summary
  paragraph says "Nothing breaks there"; Changed holds flow-keep's entries; Added holds follow_logs then Flow::keep).
  Cargo.toml, Cargo.lock, skills and plugin.json at 0.35.0 without conflict.
- Checks on the new head: fmt; cicada-examples --test docs 11; cargo test -p cicada-actors 980 passed. Not rerun after
  the rebase: workspace tests and clippy (passed before it).
