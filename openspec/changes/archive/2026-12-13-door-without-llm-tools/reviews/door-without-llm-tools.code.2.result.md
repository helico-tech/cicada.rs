Verdict: pass

## Blocking

None.

Round 1's B1 is fixed. `openspec/changes/door-without-llm-tools/specs/agent-run/spec.md` now also MODIFIES
"A run gives its door the app's tools". The header matches the live one (`openspec/specs/agent-run/spec.md:626`)
exactly, so archiving replaces it whole. The new text limits the app server and the `tool.invalid` refusal to
`claudeCode` runs. It says a `command` run drops the app section, unchecked, before its check is saved. That
matches `run.rs` and the `command` case of `a_host_policys_bad_app_section_is_refused_with_the_cause`
(`tests/run.rs:1825-1832`). The scenario "A host policy's bad app section" names a `claudeCode` spec, and the
test's first case uses `claude_code(...)`. The scenario "The app's server" names no kind. That still holds,
because a `command` spec that asks for any tool is refused with `tool.harness` (`spec.rs:303`). No other
requirement in the live `agent-run` or `sandbox-door` spec gives a run's door the app section. So the archived
spec no longer contradicts itself. `openspec validate door-without-llm-tools --strict` passes at head. I ran it in
a detached worktree, which I have removed.

The rest of the fix commit only rewraps doc comments: `policy.rs:194-196`, and `main.rs` lines 1-4, 54-55 and
107-109. It changes no code and no meaning. Both files now have no line over 120 columns from this change. The 13
long lines in `policy.rs` are older rows of the rules table. The module doc of `main.rs` now names the `CONNECT`
proxy and `/mcp` for a door without the LLM part, which takes care of round 1's note 2.

## Notes

None.

## Not checked

I ran no tests, fmt, clippy or rustdoc. I trusted the builder's checks for those. I ran no E2E, Docker or
PostgreSQL. I read only the diff from `previous` to `head` and the spec and test lines named above.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
