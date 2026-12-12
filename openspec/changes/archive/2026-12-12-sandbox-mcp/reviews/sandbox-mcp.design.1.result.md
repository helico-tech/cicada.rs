Verdict: not yet

## Blocking

1. **Output schema inside the tool schema** (design 2; spec "A result is checked"). Nested under `properties.result`, a schemars or Pydantic schema's `$ref: "#/$defs/…"` points at the tool schema's root and breaks; the API may refuse the tool and fail the run's first call. Pick: lift its `$defs` to the root, drop its `$schema`; test a schemars schema, here and in decision 6.
2. **Progress from a refused call** (design 3; spec "Progress reaches the event stream"). `progress` is emitted on the `toolCall`, before the server checks 1 to 2,000 characters, so a refused message shows. Pick: emit it on that item's `toolResult` without `isError`; add a scenario.
3. **Notifications** (design 1; spec requirement 1). "Any other method gets -32601" answers notifications too, which JSON-RPC forbids (`notifications/cancelled`). Say: unknown notifications ignored; not JSON -32700; unknown tool -32602.

## Notes

- `add_artifact`'s `/work` rule and bounds are no boundary: the agent's user can read any file and write `/out` itself (sandbox-runner 2, 5). Say so; count the files in `/out/artifacts`.
- Nothing tells the agent its answer goes through `submit_result`: fix the tool descriptions, or a line in the runner's `CLAUDE.md` when there is a schema.
- "Each problem": cap the list and check on a large stack, as `cicada-axum`'s `schema_check`; a crash loses the server.
- A temporary file a kill leaves in `/out` is kept; name it so the runner removes it.
- `2025-11-25` is missing from the versions; decision 6 should confirm the answer is accepted.

## Questions

Q1. Keep `add_artifact`, though the agent can write `/out/artifacts` itself? Pick: keep (ADR 0097), bounds advisory.

## Not checked

No `cicada-sandbox` code on `main`: checked against the sandbox-events and sandbox-runner designs. Claude Code not run: its handling of a nested `$ref` and an answered notification is unchecked.
