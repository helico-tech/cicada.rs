# Docs handoff for synchronize-mcp-capacity-test

Version: 0.40.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

None. Only the sandbox test `the_ninth_call_waits_for_a_place` and its fake MCP server changed.
The test waits up to five seconds for eight calls at the fake server and one waiting at the door
before releasing the responses. No user guidance needs updating.

## Blocking

None.

## Status

A temporary 150 ms delay before recording each `tools/call` reproduced the failure (zero calls
instead of eight). The fixed test passed under the same delay. With the delay removed, 50 consecutive
runs passed, as did all 17 MCP tests, formatting, Clippy and strict OpenSpec validation.
The full sandbox suite with all features passed all 265 tests, including 15 doctests.
