Verdict: not yet

**Blocking**

1. `started` first does not hold for `ClaudeCode` (design.md 4 and 5; no scenario). `started` comes from `init`, so a stderr line before `init` comes first, and a Claude Code that exits before `init` gives no `started`. A failed spawn or `emit` has no stated events. Pick: each harness emits `started {program}` at spawn, session and model move to `ended` (my pick: no buffering); or hold events until `init`. Add a scenario: exit 1 before `init`.

2. The prompt is an argument (design.md 5). On Claude Code 2.1.346 a prompt starting with `-` is parsed as an option: `claude -p "--version"` prints the version and exits 0. Authors are untrusted (ADR 0097); Linux caps one argument at 128 KiB. Send the prompt on stdin; add a scenario.

**Notes**

1. `delta` does not say whether it previews a `thought` or a `message`; both use the message id as `item`. Add a field.
2. Stored transcripts have `seq` gaps where deltas were; say so. Name `toolResult`'s `item` (the tool use id) and `output`'s type.
3. `cut` is `sandbox-runner`'s open decision; drop it here. `raw` on every `delta` and `toolResult` doubles lines against the 16 KiB cap.
4. `gate-policy.json` lists no crates; `scripts/ci/dependency-trees.sh` does: add `cicada-sandbox`, checking no `cicada*` crate is in its tree. Keep recordings out of `fixtures/`: `package-fixtures.py` refuses extra files.
5. `Command`: stdout/stderr order is racy, so its scenario is flaky unless the script pauses; read lossy UTF-8 like `LogLine`; `CICADA_PROMPT` has the 128 KiB cap. Use `#[async_trait]` for `dyn Harness`; kill the child on drop.

**Questions**

- Q1: Should a reader keep an unknown kind (newer image, older node) instead of failing?

**Not checked**

No live Claude Code run: per-block `assistant` lines, subagent stream events, `result.usage` with subagents, `is_error` with subtype `success`. ACP's current schema.
