# Docs handoff for door-without-llm-tools

Version: 0.40.0, unreleased. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- A `command` run drops the MCP servers (`Resolved::tools`) and app tools (`Resolved::app`) a host's own policy
  resolved for it, unchecked, before its check is saved; the policy's marks stay in `Resolved::marks`, so they still
  reach the run's record and the trifecta check of later runs' stored inputs. Its door serves no tools, and its
  `secret` step reads no tool's secret. Proved by `a_command_runs_door_gets_no_tools` in
  `crates/cicada-agents/tests/run.rs`.
- So a bad server or app section in a host policy's answer to a `command` spec no longer refuses the run with
  `tool.invalid`: the check passes without them. A `claudeCode` run still refuses it. Proved by the `command` cases of
  `a_host_policys_bad_server_is_refused_with_the_cause` and `a_host_policys_bad_app_section_is_refused_with_the_cause`.
- A run saved before keeps its saved check on replay. No API, wire, contract or version change.
- `cicada-sandbox door --help` names a door without the LLM part, which reads no key file (not in any generated
  reference). `a_door_without_the_llm_is_ready` in `crates/cicada-sandbox/tests/egress.rs` shows such a door answers
  `GET /ready` (204, as a door with the LLM part does).

## 1. A host policy's tools are re-checked for claudeCode runs only

**Where.** `docs/guide/agents.md`, `Tools` (the bullet that starts "A host's own policy sets `Resolved.tools`", about
lines 418-421).
**Text.** Replace its last sentence with: "A `claudeCode` run checks them again by the catalog's rules, the reserved
`app` and a server or tool given twice included, and refuses a bad one with `tool.invalid` before its door starts. A
`command` run drops them, unchecked, keeping the marks the policy gave, so a policy may answer every spec the same:
the door of a `command` run serves no tools and reads no tool's secret."
**Caveats.** Until 0.40.0 a `command` run with an egress profile passed a host policy's tools to its door and read
their secrets, and refused a bad one with `tool.invalid`.

## 2. A command run's door reads no secret, whatever the policy

**Where.** `docs/guide/agents.md`, the paragraph after the node's `with_secrets` example, "Every node that hosts the run
type or the door type needs the secret store" (about lines 497-500).
**Text.** "the catalog gives it no tools" holds for any policy now: "as a `command` run's door reads no key and gets no
tools, whatever the policy answers".
**Caveats.** None.

## Blocking

None.

## Status

Ran `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test -p cicada-agents --all-features`, `cargo test -p cicada-sandbox --all-features`,
`RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents -p cicada-sandbox --no-deps` and
`openspec validate door-without-llm-tools --strict`; all pass. Items 1 and 2 are proposed text; no prose is written yet.
