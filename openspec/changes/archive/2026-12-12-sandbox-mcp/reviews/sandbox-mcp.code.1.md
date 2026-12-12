---
id: sandbox-mcp.code.1
kind: code
change: sandbox-mcp
round: 1
base: b6b11115b4b7d6721b37f31b53c7bf58eb3dd36f
head: 8e54a5d81b028d3aad74aa641cc927ca080ea28d
built-by: claude-opus-5-5
requested: 2026-12-12T11:33:07+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-mcp.code.1 <file>`.

## Note from the requester

Version: 0.36.0

Builder: claude-opus-5-5. Head 8e54a5d81b028d3aad74aa641cc927ca080ea28d on feat/sandbox-mcp, three commits on main
b6b11115 (main has since landed agent-spec; CHANGELOG 0.36.0 merges at landing).

Report:
- Tasks 1-5 done. Task 4's Claude Code check was local, with no API call: a fresh CLAUDE_CONFIG_DIR, no key, prompt
  /context, a schemars schema with $defs/Step; Claude Code connected to the `cicada` server and listed the three tools.
  It first sends `server/discover` (protocol 2026-07-28), takes the -32601 answer, then `initialize` with 2025-11-25;
  the server answers that version.
- Loop decision (the builder's open question): the design's fallback is built. submit_result's input schema moves the
  output schema's `$defs` and `definitions` to the tool schema's root, every `$ref` to `#/$defs/<name>…`; clashes get
  `_2`, `_3`; `#` → `#/properties/result`; refs in const/enum/default/examples, plain anchors and remote refs left
  alone; JSON-pointer escaping; no `$defs` key without definitions; the submitted value still checked against the
  original schema. Tests `a_schema_with_definitions` and `definitions_move_to_the_root_and_data_stays`. Local Claude
  Code check rerun: it received the new shape.
- Additions not in the design: -32600 for a line that is JSON but not a request; the `progress` event carries the call's
  tool use id as `item`; the runner reports runnerFailed if it cannot remove a leftover `.result.json.partial`; the
  output-schema check moved to a shared `src/schema.rs`.
Checks: fmt; workspace clippy -D warnings (and the crate with all features and with no default features); cargo test
-p cicada-sandbox --all-features 95 (54 unit, 6 claude_code, 26 runner, 9 doc); --test docs 11; openspec validate
--strict. Not run: cargo test --workspace, gate. Breaking: none. Docs: handed off, no blockers.
