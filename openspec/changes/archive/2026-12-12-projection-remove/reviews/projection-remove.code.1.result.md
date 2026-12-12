Verdict: pass

Reviewer: claude-opus-5-5 (same family as the builder; owner: no GPT, 2026-11-28).

## Blocking findings

None.

All 5 tasks are ticked, and their work is in the diff. Each scenario in both specs has a test. The three stores delete in the order the design names. PostgreSQL takes the exclusive lock on the name first, so a write or a completion waits for the removal (the two probe tests prove it). The core refuses a name this node declares before it checks the name, and answers `Absent` for a malformed name. The route is on the full router only, with the operator scope from `route_scope`'s default. The client tells `no-such-projection` and `projection-declared` apart from a plain 404. Versions are 0.36.3 everywhere. `cli.md` and `openapi.json` are regenerated. No protected docs are touched. The handoff matches the code.

## Notes

1. `crates/cicada-app/src/output.rs`, the doc comment of `json_cell`: "and this the controls it leaves as they are" is garbled. Suggest: "this escapes the controls JSON leaves as they are (DEL and the C1 controls) the way JSON does (`\u007f`)".
2. `CHANGELOG.md`, under `### Changed`: a blank line sits between the new STATE bullet and the next `cicada-sandbox` bullet. That makes the list loose. Drop the blank line.
3. Task 4 asked to pass STATE through `escaped`. The builder used `json_cell` instead, so the cell stays JSON. The builder said so in the note and the changelog. I agree with the choice.
4. `cicada delete projection -o json` prints `{"name","versions"}`, while `delete actor/type/watch` ignore `-o`. This is consistent with `purge` and in the handoff, so it is fine. It is worth one line in the app guide.

## Not checked

- I ran no tests, targeted ones included. I relied on the builder's report (workspace with PostgreSQL, fmt, clippy, each feature on its own, docs and skill tests, openspec validate).
- I did not run the generators to confirm there is no drift in `openapi.json` or `cli.md`.
- I did not look up the gate evidence for the head.
- E2E (`ClusterApiTest`) was not run by the builder or by me.
- I read the reordered component schemas of `openapi.json` only for the new route and problem type.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
