Verdict: not yet

## Blocking

B1. Contradiction: `proposal.md`, What Changes, E2E bullet (a fake server where a listed tool works, TLS or a CA)
against design decision 5 and Decided (an unresolvable host, no CA). Rewrite it.

B2. Unstated dependencies on `sandbox-door-mcp` (decisions 2 and 5): (a) a server without a secret gets no key file,
but door-mcp decision 1 does not make `credential_file` optional; (b) the E2E expects a call the door cannot send (DNS
failure) to be a tool error counted in `errors`; door-mcp names only size, time and redirects. State both here; give
them to the door-mcp builder now (no code yet), with a door scenario for an unreachable server.

B3. Nothing checks that the pinned Claude Code uses `door` (decision 3): the fake `claude` only reads `mcp.json`.
`sandbox-egress-run`'s recording saw Claude Code use the proxy in absolute form when `NO_PROXY` missed the door; its
MCP client may differ. Add a first task, a no-key recording as in `sandbox-egress-run` decision 6: `initialize` and
`tools/list` reach `http://door:8080/mcp` in origin form with the bearer; the protocol version asked; any `GET /mcp`;
whether it waits for the list before its first turn.

## Notes

1. Breakage: an older door image exits 2 on `door.json` with `mcp` (`deny_unknown_fields`), failing a run with
   tools; an older agent image runs without `door`, tools silently missing. Name both; hand to operations.
2. Name the per-tool type of `RunMcp.tools` (calls, errors) in decision 4 and Breakage.
3. E2E: a `.invalid` host; give the server a `secret`, so its key file reaches the door in Docker.
4. `IN_BYTES` (1 MiB, "door.json and the key") now holds a key per server: bound it or fix its comment.

## Questions for the owner

None.

## Not checked

No build or test; Claude Code's MCP client and timeouts.
