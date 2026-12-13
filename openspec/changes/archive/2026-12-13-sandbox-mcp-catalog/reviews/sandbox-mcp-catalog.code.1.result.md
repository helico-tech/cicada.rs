Verdict: pass

## Blocking findings

None.

All five tasks are ticked and their work is in the diff. Every scenario has a test:
- agent-spec: "A listed tool", "A bad tool name", "An unknown tool", "A tool that brings all three", "A bad server" (each cause, the 64-character name included) and "A command run with tools" are in `tests/mcp.rs`.
- agent-run: "A host's policy gives a bad server" is `a_host_policys_bad_server_is_refused_with_the_cause` in `tests/run.rs`. It covers both harnesses, checks the journal stops at `["setup", "check"]` and that no container was created.

The rule order follows design decisions 2 and 4. Versions are 0.37.0 in `Cargo.toml`, both skills and `plugin.json`. The changelog entry is under `### Added` of 0.37.0, unreleased. No protected docs are in the diff. The handoff matches the code at head.

## Notes

1. `crates/cicada-agents/src/egress.rs:192`: the doc of `Marks::check` still says the catalog runs it "on a spec's mounts, profile and server tools". Add tools.
2. `ResolvedServer::check` (`mcp.rs:122`) and `tool.invalid` accept two servers of the same name, or a tool listed twice, in a host policy's `Resolved.tools`. The door's `<server>__<tool>` would then be ambiguous. This belongs as a line in `sandbox-door-mcp` or `sandbox-mcp-run`.
3. A host policy that gives valid tools to a `command` spec passes `tool.invalid`, and they are saved but never used. This is harmless until `sandbox-door-command`; the guide could say so.
4. The agent-container snapshot also rewraps the descriptions of `Marks` and `ResolvedLlm`. They were already stale at base. Harmless.
5. The handoff places the guide text "beside the egress profiles' and the server tools' subsections". `docs/guide/agents.md` at head has neither subsection yet: they come from earlier handoffs.

## Not checked

- I ran no tests, build, clippy, doc or fmt. I rely on the builder's report for those.
- I did not verify gate evidence for head: `gate.py status` reports only on the main checkout at fd457347.
- I did not review the door, the runner or the run's later use of `Resolved.tools`; they are out of scope.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
