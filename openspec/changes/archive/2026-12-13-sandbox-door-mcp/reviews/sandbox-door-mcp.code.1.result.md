Verdict: pass

Reviewed 1a695575..12cc13ad. Taken by the same family (Claude) on the owner's no-GPT rule.

## Blocking findings

None. All 5 tasks are ticked and their work is in the diff. Each of the 11 added scenarios has a test (`tests/mcp.rs`, or the bad-config cases of `tests/door.rs`), and "Another endpoint" still has its test. Decisions 1 to 5 match the code. No protected docs were edited. Versions are 0.37.0 everywhere. The changelog has an `Added` entry and the intro line. `docs-handoff.md` is true to the code.

## Notes

1. `door/tools.rs:188`: the agent's tool error includes reqwest's error text, which holds the server URL. Some providers put a key in the URL path. `why.without_url()` would keep the URL from the agent.
2. `tools.rs:340` (`brief`): the server's `code` is printed without a length limit, into the log and into the "refused initialize" tool error. A server can fill stderr with up to 4 MiB. Cut it the way `logged` does.
3. A call still running when the 5-second grace ends counts in `calls` but not in `errors`, so `usage.json` shows it as a success. The design does not say how to count it.
4. A list task that panics is skipped without a log line (`tools.rs:465`). Every other failure is logged.
5. Some doc comments are wrapped unevenly: `main.rs` ("Exits 2") and the doc of `handle` in `server.rs`.

## Not checked

I ran no tests, clippy, fmt, gate or E2E, and did not confirm the builder's 40 runs in a row. Nothing was tried against real Claude Code or a real MCP server. The merge onto newer main was not checked beyond the builder's note; the catalog's server-name rule on main matches the door's.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
