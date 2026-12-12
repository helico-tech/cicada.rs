Verdict: pass

## Blocking findings

None.

## Notes

1. `crates/cicada-sandbox/src/mcp.rs:363-366`: `top_level_id` was inserted between `/// A JSON-RPC error answer.` and `fn error`. Its doc now starts with that line, and `error` has no doc. Move the line back.
2. `crates/cicada-agents/src/spec.rs:165`: a doc line of 132 columns. rustfmt does not wrap comments, so the 120-column rule is not enforced there.
3. `cicada_agents::PatchState` and `cicada_sandbox::PatchState`: two public enums with one name and different variants. `end.rs` already aliases one. A host that uses both must do the same.
4. The fresh index hashes every file. So a CRLF blob under an explicit `text eol=lf` attribute is in the patch even when the agent did not touch it. I checked this by hand with git 2.54. `git status` shows the same file as modified after a clone, so this is git's own rule. A one-line caveat in handoff item 3 would help.
5. `changes.rs` `Group::drop` kills the group again after it is empty. Its id could in theory be reused by then. The risk is negligible, but the comment "also after git is reaped" holds only while members are left.

Checked: all 6 tasks are ticked and in the diff. Every scenario of the four deltas has a test (runner.rs, end.rs, tests/run.rs, tests/spec.rs, the mcp tests, and the E2E step for the process-1 kills). The contracts are regenerated (3/3). `AGENTS_VERSION` is 2. The version is 0.36.3 in Cargo.toml, both skills and plugin.json. The CHANGELOG has Added and Changed entries. No protected docs are edited. The handoff matches the code.

## Not checked

I ran no test, clippy, fmt or E2E. I did not check whether `main` has moved since base.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
