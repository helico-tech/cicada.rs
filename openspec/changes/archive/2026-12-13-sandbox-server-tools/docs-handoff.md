# Docs handoff for sandbox-server-tools

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A Claude Code run may use the API's server tools that the catalog's LLM section names, such as `web_search` (Claude
Code's WebSearch). A spec asks for them by name; the door lets through only those the run asked; the trifecta rule
counts them, each as untrusted content and a way out unless the catalog marks it otherwise. `trifecta` moves to the
catalog's last rule, so every part is looked up before the marks are judged. No existing catalog or spec behaves
differently: a run that asks no server tool gets none, as before.

Public items, all in `cicada-agents`:

- `LlmConfig.server_tools: BTreeMap<String, ServerToolConfig>` (TOML `[llm.serverTools.<prefix>]`), keyed by the type
  prefix the door matches: lowercase letters, digits and `_`, not empty, and no key the start of another.
- `ServerToolConfig` (`marks: BTreeSet<Mark>`, `[untrusted, exit]` by default and left out of the JSON then) with
  `new()`, `Default` and `counted_marks()`, which always holds `exit`.
- `HarnessSpec::ClaudeCode.server_tools: Vec<String>` (JSON `serverTools`, left out when empty).
- `ResolvedLlm.server_tools: Vec<String>` (left out when empty; a run saved before has none), written into
  `/in/door.json`'s `serverTools`; `ResolvedLlm::server_tools(self, config, names)`, the setter for a host's own
  policy, which refuses a name the section does not hold and uses a repeat once. `ResolvedLlm::new` sets none.
- New refusal rule `llm.serverTool` (the catalog's, after `llm.model`). `ResolvedLlm::check`, and so the run's
  `llm.invalid`, also refuses a resolved server tool that breaks the key rule.
- `Catalog::new` fails with the entry `llm.serverTools.<key>` for a bad key, or one that is the start of another.

Proven by `crates/cicada-agents/tests/server_tools.rs` (`the_server_tools_and_their_default_marks_read_from_toml`,
`a_bad_server_tool_fails_to_load`, `a_server_tool_the_catalog_names_resolves`, `an_unknown_server_tool_is_refused`,
`a_server_tool_with_private_data_is_refused`, `trifecta_is_the_last_rule`,
`resolved_llm_server_tools_refuses_an_unknown_name`), by `the_door_gets_the_runs_server_tools` and
`a_host_policys_bad_server_tool_is_refused_with_the_cause` in `crates/cicada-agents/tests/run.rs`, by
`private_data_and_a_way_out_are_refused` in `tests/egress.rs` (now: an unknown model with the three marks is refused
`llm.model`), and by the rustdoc example of `LlmConfig`, which now has `[llm.serverTools.web_search]`. The run's, the
agent container's and the door's contract snapshots are recorded again at version 4 (`AGENTS_VERSION` stays 3). No
guarantee row changes; no doctest of the guides breaks.

## 1. Server tools, for the agents guide

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`: beside the LLM section's and the egress profiles'
subsections (the latter from `sandbox-egress-catalog`'s handoff, item 1, if written by then), and the spec's bullet
list.

**Text.** In the bullets: "`harness.serverTools` (Claude Code only) names the API's server tools of the catalog's LLM
section that the run may use, such as `web_search`."

Then, the substance:

- A server tool is a tool the API runs itself, such as web search: the agent's request names it, the API runs it and
  bills it per request. The door lets a server tool through only when the run asked for it, by its type prefix
  (`web_search` lets `web_search_20250305` through).
- The catalog names them under `[llm.serverTools.<prefix>]`. A key is lowercase letters, digits and `_`, and no key may
  be the start of another (`web` beside `web_search`), as the door would let the longer one through under the shorter
  one's marks; the catalog fails to load with the entry `llm.serverTools.<key>`.
- A spec asks for them with `"harness": {"kind": "claudeCode", "serverTools": ["web_search"]}`. An unknown name is
  refused with `llm.serverTool`; a name given twice is used once. A `command` spec has no such field.
- Marks: a server tool is `untrusted` and `exit` by default, as a search reads the world and its query goes out; it is
  always an `exit`, whatever its `marks` say. So a run with a private mount and `web_search` is refused with
  `trifecta`, naming `serverTool web_search`, unless the host marks the mount `[]` or the tool `marks = ["exit"]`.
- Cost: no cap of its own. The door counts each server-tool request at the model's `serverToolRequest` price against
  the run's budget; that count is an estimate that can be lower than the bill (as the door's usage already says).
- Claude Code's WebFetch is no server tool: it fetches through the run's egress profile and the door's proxy, and only
  summarises through the LLM. Give a run the hosts it should fetch with a profile, not a server tool.
- A host's own policy gives a spec's server tools with `ResolvedLlm::new(...)?.server_tools(&config, names)?`; the run
  checks them again (`llm.invalid`).

A TOML example, the same as the rustdoc example of `LlmConfig` (compiled there):

```toml
[llm.serverTools.web_search]   # Claude Code's WebSearch; marks untrusted and exit by default
```

With the catalog of `sandbox-egress-catalog`'s handoff (`mirror` private by default),
`{"harness": {"kind": "claudeCode", "serverTools": ["web_search"]}, "mounts": ["mirror"]}` is refused (`trifecta`:
private data (mount mirror), untrusted content (serverTool web_search), a way out (serverTool web_search)); with
`docs` instead of `mirror` it resolves. Checked by `a_server_tool_with_private_data_is_refused`.

**Caveats.** The door still refuses a server tool's own blocks (`server_tool_use`, `web_search_tool_result`) when a
request carries them back. Claude Code's WebSearch is a single side request, so it sends none, unless the API answers
with `pause_turn` and Claude Code continues the turn; the run against the real API (`sandbox-real-run`) checks that.
Until then, a long search may be refused mid-turn. The marks are the host's statement; Cicada cannot check them.

## 2. The rules' list, for the agents guide

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`, the paragraph that starts "The rules, in the order
they are checked".

**Text.** The catalog's rules are now, in order: `image.unknown`, `mount.unknown`, `egress.unknown`, `limits.time`,
`limits.cpu`, `limits.memory`, `limits.output`, `llm.model`, `llm.serverTool`, `llm.budget` and `trifecta` last. This
replaces the order in `sandbox-egress-catalog`'s handoff, item 2 (archived), which put `trifecta` after
`limits.output` and before the `llm.*` rules. The list on `Refusal` in the rustdoc has them in this order.

## 3. Upgrade to 0.37.0

**Where.** `docs/how-to/upgrading.md`, the 0.37.0 section.

**Text.** Host code that builds `HarnessSpec::ClaudeCode` field by field adds `server_tools` (an empty `Vec` for
none), beside its `budget`. Host code that matches on `Refusal.rule` meets `llm.serverTool`, and finds `trifecta` after
the `llm.*` rules: a spec with both a bad model and the three marks is now refused `llm.model`. A host's own policy
that wants server tools sets them with `ResolvedLlm::server_tools` and adds their marks to `Resolved.marks` itself.

## Blocking

None.

## Status

Built on `main` at `a349d70c` (Archive sandbox-egress-run). Checks run: `cargo fmt --all --check`;
`cargo clippy --workspace --all-targets -- -D warnings` and `cargo clippy -p cicada-agents --all-targets --all-features
-- -D warnings`; `cargo test --workspace` with PostgreSQL (5156 passed, 0 failed); `cargo test -p cicada-agents
--all-features` (164 passed); `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`;
`bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-server-tools --strict`. All passed. All text above is
proposed; no protected prose was written.
