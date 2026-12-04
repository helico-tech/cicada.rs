---
id: register-cleanup.code.1
kind: code
change: register-cleanup
round: 1
base: 92bb85d5e0551ccea823249746d2dc15486ba927
head: c731573a080697115867af292690eb684ca73626
built-by: claude-opus-5-5
requested: 2026-12-04T12:37:12+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done register-cleanup.code.1 <file>`.

## Note from the requester

Version: 0.30.2
Fast lane. Builder report (claude-opus-5-5): 4 tasks done on feat/register-cleanup, rebased on main 92bb85d5, head c731573a (5 commits).
- Private helper register_for_start(store, actor, contract) -> Option<StartProblem> in runtime/system.rs: registers and maps the result only; start-up (do_initialize) and TestActorsBuilder::build use it; register_unhosted deleted. Re-export in runtime/mod.rs behind cfg(feature = "testing").
- TestActorsBuilder::register runs limits::check_contract first with the old text, as before; start-up runs no check (the loop ruled behaviour must stay identical; the first build had added the check to start-up; fixed in c731573a, task 1 reworded).
- Comment in crates/cicada-actors/tests/dead_letters.rs wrapped at 120.
- 0.30.2 in version places; CHANGELOG 0.30.2 unreleased with one internal Changed line; handoff: none.
Checks on c731573a: fmt; clippy -p cicada -p cicada-actors all-features -D warnings; cargo test -p cicada --all-features 1945 passed; dead_letters 23; cargo check -p cicada none/sqlite/postgres/testing; examples docs 11, skill 18; openspec validate strict.
Out of scope: worker.rs keeps its own conflict mapping.
