Verdict: pass

Reviewed 12cc13ad..245da83a (fixes 1e48b7d7, 245da83a). Same-family review (Claude), on the owner's no-GPT rule.

## Blocking findings

None. All five round-1 notes are fixed. `cause()` (tools.rs:353) strips the URL and walks the error's sources, and is used at both reqwest error sites. `brief` cuts the error code. `Ledger::start_call`/`end_call`/`cut_calls` and the `Underway` guard count a call cut at the stop as an error, and a call whose client left as no error. `cut_calls` runs while axum's connection tasks are still alive, so the order holds. A panicked list task is logged with its server's name. Each fix has a test. No protected docs changed. Version 0.37.0 everywhere.

**Test count.** `--list` gives 244 at head and 239 at 12cc13ad, so round 1's "254" was a miscount. No test was dropped: one was renamed and five were added.

**Real time.** I accept the departure. The AGENTS.md virtual-time rule covers the actor runtime with `TestActors`, which cicada-sandbox does not use. A paused clock skips ahead while the door waits on real sockets, which fires reqwest's connect and pool timers. `with_mcp_times` follows `with_seam`, a unit test pins 30 s, 120 s and the "120 seconds" text, and both scenarios stay covered.

## Notes

1. tests/mcp.rs:412: `< 4 * LIST_TIME` does not prove "asked at once": github answers at once, so a list that asks one server after another also passes. It is also the assertion most likely to flake on a busy gate. Drop it, or let both servers hang and assert that both saw `tools/list`.
2. design.md (Tests) and tasks.md task 4 still say "on virtual time". Fix them before archiving.
3. The docs of `McpToolUsage::errors` (usage.rs:66) and `serve` (server.rs:309) do not say that a call cut at the stop is counted as an error.
4. tests/mcp.rs:248 is a stale comment: no test pauses the clock now.
5. The stop's log line names `github/create_issue`, while request lines name `github__create_issue`.

## Not checked

I ran only `--list`: no tests, fmt, clippy, gate or E2E. I did not test against real MCP servers or Claude Code. That TLS errors carry no URL path comes from reading the code only.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
