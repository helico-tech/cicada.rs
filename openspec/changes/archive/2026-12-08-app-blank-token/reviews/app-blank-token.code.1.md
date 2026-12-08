---
id: app-blank-token.code.1
kind: code
change: app-blank-token
round: 1
base: 0106b137f07e3413ef2f18d951271bc5597d5322
head: 64d3272f32d72637b2269ca5b83205c9eccfdc17
built-by: claude-opus-5-5
requested: 2026-12-08T20:24:28+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done app-blank-token.code.1 <file>`.

## Note from the requester

Version: 0.33.1

Builder report (claude-opus-5-5), head 64d3272f32d72637b2269ca5b83205c9eccfdc17, rebased on main 0106b137 (which holds
the landed rustdoc-touchups and its 0.33.1 version places).

1. resolve_or trims every token through a new config::trimmed; a blank one counts as none. A blank CICADA_SERVER or
   CICADA_CONTEXT counts as unset; --server and --context are used as given.
2. CommandContext::target trims default_token; rustdoc updated.
3. settings::http_target no longer removes blank variables; calls resolve with the environment as it is. worker_mode
   unchanged; worker --store --token "" still refused.
4. config set-context stores the token trimmed, none when blank.
5. CHANGELOG: one 0.33.1 section for the batch, Fixed entry added (Changed line is rustdoc-touchups'); docs-handoff.md.
6. Finishing checks.

Checks on the rebased head: fmt clean; clippy -p cicada-app --all-targets --all-features -D warnings clean;
cargo test -p cicada-app --all-features with PostgreSQL 290 passed (lib 163, app 52, cli 37, worker_http 19,
others 19), cli.md check included, 9 doctests; cicada-examples --test docs 11 (and --test skill 18 before the rebase);
cargo check -p cicada-app with no feature and each of sqlite, postgres, tui alone; cicada-axum openapi 15;
openspec validate --strict. Not run: E2E (batch gate), cicada-examples --doc.

Docs: handed off, no blockers: guide/app.md "Server and credentials" and the "Default token" bullet; an
"Upgrade to 0.33.1" section in how-to/upgrading.md.
