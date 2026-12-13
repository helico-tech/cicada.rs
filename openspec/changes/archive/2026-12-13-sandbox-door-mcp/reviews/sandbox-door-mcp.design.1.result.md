Verdict: not yet

**Blocking**

1. A failed listing (design.md, decision 3): no behaviour or scenario for a server whose `tools/list` times out, redirects or errs. Leave its tools out, fail the whole answer (Claude Code then loses every door tool), or ask again? At 10 × 30 s per server, in turn, the listing can outlast Claude Code's own time-out (SDK default 60 s; not checked). I would ask all servers at once under one bound, and log and leave out a failed one.
2. A contradiction. In `openspec/specs/sandbox-door`, "The door lets through only what the run may use" refuses every path but messages and token counting (404). Modify it to allow `/mcp`.
3. "A bad entry" (decision 1) is not defined, and door names collide: `a_`+`x` and `a`+`_x` both give `a___x`, and a server can repeat. List the checks, a shared name included. I would also drop `_` from server names in the unbuilt `sandbox-mcp-catalog`.
4. "Opened again once" after a `404` (decision 4): per run or per call? Is the call resent? I would reopen per call and resend: the server ran nothing.

**Notes**

1. Nothing caps calls at once (4 MiB each; one app-wide credential's rate limit). Take a place, as the LLM does.
2. SIGTERM: no call starts after it; one under way gets the 5 s grace.
3. Nothing reads `DoorUsage.mcp` into `RunEnd`: give that to `sandbox-mcp-run`, or drop it. Is `errors` one count or per tool?
4. Name the protocol versions and the `MCP-Protocol-Version` header, whether `/mcp` takes `x-api-key`, and the rules for 413, 405 and `-32601`.
5. The spec lacks scenarios for a redirect, a too-large answer, a reopen and a bad entry.

**Questions for the owner:** none.

**Not checked:** Claude Code's MCP time-outs; the MCP transport text (from memory); nothing built or run.
