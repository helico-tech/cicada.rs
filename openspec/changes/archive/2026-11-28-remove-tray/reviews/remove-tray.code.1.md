---
id: remove-tray.code.1
kind: code
change: remove-tray
round: 1
base: b6603913fe1a5233d86756799156a8bad0803cd1
head: 89e7864cca4b5ded126a5746ae66e9b0d68578ef
built-by: claude-opus-5-5
requested: 2026-11-28T19:14:36+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done remove-tray.code.1 <file>`.

## Note from the requester

Version: 0.26.0

Builder's report (claude-opus-5-5), head 89e7864cca4b5ded126a5746ae66e9b0d68578ef on feat/remove-tray:
- Tasks 1–5 done. Docs: owner fixes integrated: the nine paths of aa337f81 (README.md, AGENTS.md, docs/architecture.md, docs/how-to/install.md, docs/README.md, docs/guide/app.md, docs/guide/core.md, docs/how-to/upgrading.md, skills/cicada/SKILL.md) folded into the crate-deletion commit 8a18928e; the change loop checked they equal aa337f81.
- Checks: --doc 53, --test docs 11, --test skill 18; fmt, clippy -D warnings clean; cargo test --workspace --no-fail-fast with PostgreSQL 3809 passed 0 failed; script tests 127; dependency-trees.sh ok; openspec validate --strict valid. Gate evidence not yet recorded (the lock was held by the change loop's gate run); the change loop runs it before landing.
- Departures: none. `Contexts`, `ContextFile::resolved_path`, `set_server_and_token` and the host parser had no users left and were dropped (task 2 allows it); their tests use `set_context` and `resolve_path`. `Worker::stop` is identical to before `end_grace`.
- Breaking: no `cicada-tray` from 0.26.0; `App::on_worker_ready` and `WorkerReady` (0.25.0) removed; unreleased `StopNow`, `Worker::end_grace` and the config-file exports never ship.
- Example: a config path named `tray.toml` is accepted again; names ending in `.lock` are still refused.
