Verdict: pass

Reviewer: claude-opus-5-5, same family (owner: no GPT, 2026-11-28).

## Blocking

None.

## Notes

1. Task 5 is not ticked. Its only open item is `AgentRunDockerTest`, whose door-end flake the builder also saw on
   main 74001751. Tick task 5, or say why it is open, once the flake fix lands.
2. `crates/cicada-agents/src/run.rs:449` and the CHANGELOG's route entry say a secret name `FolderSecrets` would refuse
   makes every request `503`. The router only logs when built (`tools.rs:235`), so a custom `SecretStore` that accepts
   the name serves normally. Fix: say "with `FolderSecrets`", or answer `503` for such a name.
3. The app's URL rule is in two places: `check_app` (`cicada-agents/src/mcp.rs`) and `url_rule(.., any_http)`
   (`cicada-sandbox/src/door/mod.rs`). They agree today and both are tested. Change both together.
4. Style: added lines over 120 columns, such as `lib.rs:13` (159), `tools.rs:235` (131) and some CHANGELOG lines.
   `cicada-sandbox/src/door/mcp.rs:76-77` breaks its line at "and there / is at least one tool".
5. Re-recording `test.agent-container.json` also brings in an earlier change's `Marks` description. This does no harm.

Checked: tasks 1-4 are in the diff, every scenario has a test, the version is 0.37.0 everywhere, there are doc
comments, no protected docs were edited, and the handoff matches the code.

## Not checked

I ran no tests, no gate evidence, no `openspec validate` and no E2E/Docker (the caller asked me not to). For fmt,
clippy, the tests and the feature builds I relied on the builder's report. I did not check that the flake also
happens on main.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
