Verdict: fix needed

## Blocking

1. `openspec/changes/door-without-llm-tools/specs/agent-run/spec.md`: the delta limits "A run checks its resolved
   tools again" to `claudeCode` runs. It leaves the live requirement "A run gives its door the app's tools"
   (`openspec/specs/agent-run/spec.md:626-640`) unchanged. That requirement still says a run whose policy holds the
   app's tools gives them to its door, and that its check refuses a bad app section with `tool.invalid`. Its scenario
   "A host policy's bad app section" says "a run ... ends at its check with `tool.invalid`". For a `command` run, both
   are now false: `Checked::tools` drops `app`, and the `command` case of
   `a_host_policys_bad_app_section_is_refused_with_the_cause` asserts the opposite. To see it, compare
   `git show 6fea367c:openspec/specs/agent-run/spec.md | sed -n 626,640p` with `run.rs:758-762`. Once archived, the spec
   contradicts itself. Fixed: the delta also MODIFIES that requirement so the app server and the `tool.invalid`
   refusal apply to `claudeCode` runs, with a `command` run dropping the section. Its scenario names a `claudeCode`
   spec, the same fix as design round 1's B1. `openspec validate --strict` passes.

## Notes

1. `crates/cicada-sandbox/src/main.rs:105` is 144 columns and line 53 is 121. rustfmt does not wrap comments, so
   the 120-column rule is not enforced here.
2. `main.rs:3` (module doc): "for a door without the LLM part, to its egress hosts only" leaves out `/mcp`. Decision
   3 and `door/mod.rs:47` say such a door still serves `/mcp` from `door.json`'s `mcp`.

## Checked and fine

- The drop happens in `Checked::tools` inside the `check` step, before the step's result is saved. The door's
  request and the `secret` step read only the saved check, so replays agree.
- The marks stay in `resolved.marks` and still reach `inputs::apply`'s trifecta check and the run's record.
- `claudeCode` runs are still checked and refused as before; the tests keep that case.
- `a_command_runs_door_gets_no_tools` proves the saved check has no `tools` or `app`, the marks are kept, the vault
  is never asked, the door's request has no `mcp` and `without_llm` is set, and the only secret file is `door.json`.
- Tasks are ticked. Every scenario in the deltas has a test.
- Versions are 0.40.0 throughout. CHANGELOG has the lines. No protected docs are touched.
- The handoff is true to `docs/guide/agents.md:418-421` and `:497-500`.

## Not checked

I ran no tests (the builder's checks are trusted), no E2E and no PostgreSQL.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
