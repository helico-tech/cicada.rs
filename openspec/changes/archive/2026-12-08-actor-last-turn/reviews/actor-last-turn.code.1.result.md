Verdict: fix needed

Reviewer: claude-opus-5-5 (same family as the builder; owner: no GPT, 2026-11-28).

## Blocking

1. `openspec/changes/actor-last-turn/docs-handoff.md`, "What changed" (6th bullet) and section 6 Text: "the tables and
   the TUI do not show it". This is untrue. The TUI's describe screen shows the whole actor view:
   `crates/cicada-app/src/tui/fetch.rs:265-268` does `client.get_actor(a)` then `serde_json::to_value`, and
   `ui.rs:377` draws it as JSON or YAML. So `lastTurnAt` appears there. Only the actor screen's facts (`fetch.rs`
   about line 240) and the tables leave it out. Fixed: both places say the tables and the TUI's actor facts do not
   show it, and the TUI's describe view does.

## Notes

1. `crates/cicada/src/runtime/results.rs:116-118`: the `ActorSnapshot` rustdoc says "read from an older server, which
   does not send it, also `None`". `ActorSnapshot` is never decoded from a server. It is only built from a store
   record (`runtime/system.rs:154`). Keep that clause on `ActorView` only.
2. Nothing tests that a claim-limit failure sets the time. It is covered by how the code is built:
   `claim_limit_commit` goes through `Backend::commit` with `Failed`, which the failure case of `last_turn.rs` covers.
   No spec scenario asks for its own test.
3. At landing, merge `## 0.33.0 — unreleased` into the section that give-back-check opened on main. The builder
   already noted this.

Checked and fine:
- All tasks are ticked, and each spec scenario has a test. "An old binary" relies on the existing refusal tests
  (`sqlite_store.rs:131`, `postgres/store.rs:58`).
- All three stores set the column only in the release statement of a committed, non-stop commit, using the
  transaction's fixed store time. That time equals `finished_at`: PostgreSQL's `tx.now()` is cached, and SQLite and
  memory pass the same `now`.
- The other lease releases (release, the expired-lease voids in cancel and purge) leave it alone.
- A restart in place on PostgreSQL sets it to NULL. SQLite and memory remove the row and insert a new one.
- Every row read goes through `actor_columns!`.
- The migration is appended, the versions are 0.33.0 everywhere, `openapi.json` is regenerated, and no protected docs
  are touched.

## Not checked

- I ran no tests, E2E or gate. I relied on the builder's report.
- I did not check the PostgreSQL `Old::run(9)` harness beyond reading it.
- I did not check the CHANGELOG merge against main.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
