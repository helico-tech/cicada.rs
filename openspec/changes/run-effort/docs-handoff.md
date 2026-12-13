# Docs handoff for run-effort

Version: 0.39.0, unreleased (opened by `sandbox-door-command`). Refresh the dependency pins of
`docs/how-to/install.md` once it is published.

## What changed

- A `claudeCode` spec takes an optional `effort`: one of `low`, `medium`, `high`, `xhigh` and `max`, lowercase in JSON
  (`cicada_agents::Effort`). Another level fails to parse, and serde's message names the levels. The run writes it
  into the run file's harness only when set; the runner starts Claude Code with `--effort <level>` after
  `--max-turns`. Without it, no `--effort`: Claude Code's own default (`medium` on Claude Opus 5.5).
- `cicada-sandbox`: the run file's Claude Code harness has `effort` (`cicada_sandbox::Effort`, the same levels),
  `ClaudeCode` has the field `effort` and the builder `ClaudeCode::effort`. A runner older than 0.39.0 refuses a run
  file that names `effort` (`badInput`), as its harness denies unknown fields.
- The door checks a request's top-level `output_config` as a `system` message's: an object holding only `effort`, a
  string, or empty. Anything else (`format`, `task_budget`, another key, an `effort` that is not a string, a value
  that is not an object) is refused 403 `permission_error` under the rule `field`, the message naming
  `output_config`. Before, the door forwarded it unchecked. The level itself is not checked: the API checks it.
- Contracts: the spec's `effort` changes the agent run's and container's contract, under `sandbox-door-command`'s
  raise (`AGENTS_VERSION` 5, no second raise); the snapshots were recorded again.
- Rust API: both `HarnessSpec::ClaudeCode` variants (`cicada_agents::HarnessSpec` and `cicada_sandbox::HarnessSpec`)
  gain the field `effort`, so a struct literal or a pattern without `..` stops compiling.

Tests: `a_claude_code_spec_takes_each_effort_level_and_refuses_another_naming_them` (`crates/cicada-agents/tests/spec.rs`),
`the_run_file_names_the_specs_effort_and_none_without_it` (`crates/cicada-agents/tests/run.rs`),
`claude_code_gets_the_effort_of_the_run_file` and `a_run_file_with_another_effort_is_bad_input`
(`crates/cicada-sandbox/tests/runner.rs`), `the_arguments_are_the_harness_own` (`src/claude_code.rs`),
`a_claude_code_harness_names_its_effort_in_lowercase` (`src/run_file.rs`), and
`a_requests_effort_or_empty_output_config_passes` and `another_top_level_output_config_is_refused_naming_it`
(`crates/cicada-sandbox/tests/door.rs`).

## 1. The harness's fields

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`, the bullet that starts "`harness` is".
**Text.** Add `"effort"?` to the Claude Code shape: `{"kind": "claudeCode", "model"?, "maxTurns"?, "budget"?,
"serverTools"?, "effort"?}`, and a sentence: "From 0.39.0 `effort` is Claude Code's `--effort`: `low`, `medium`,
`high`, `xhigh` or `max`. A higher level thinks longer and spends more of the budget. Without it, Claude Code's own
default (`medium` on Claude Opus 5.5)."
**Caveats.** A spec with `effort` needs the agent image of 0.39.0 or later: an older runner ends the run `badInput`.
The catalog sets no maximum level; the budget bounds what a higher level costs, and a host's own policy may refuse a
spec.

## 2. What passes the door

**Where.** `docs/guide/agents.md`, `What passes to the LLM`, the bullet `The body:`.
**Text.** After "a top-level field outside the ones Claude Code sends (so `mcp_servers` and `container` are refused)",
add: "a top-level `output_config` that is not an object or holds anything but a string `effort` (Claude Code sends the
spec's effort there; `format` and `task_budget` are refused, naming `output_config`)".
**Caveats.** The level is not checked against a list. Effort changes how many tokens a turn uses, which the door counts
and `max_tokens` caps, not a token's price.

## 3. Upgrade note

**Where.** `docs/how-to/upgrading.md`, the heading for 0.39.0 that `sandbox-door-command`'s handoff asks for.
**Text.** Three more breaks: "The agent contract snapshots' raise also covers the spec's `effort`: record them once.
Both `HarnessSpec::ClaudeCode` variants, in `cicada-agents` and `cicada-sandbox`, have the field `effort`: add
`effort: None` to a struct literal, or `..` to a pattern. The door refuses a top-level `output_config` other than a
string `effort`, which it forwarded before; the pinned Claude Code sends only that. A spec with `effort` needs the
agent image of 0.39.0: move the catalog's image to it before authors use the field."
**Caveats.** A spec without `effort` runs on an older agent image as before.

## Blocking

None.

## Status

All proposed text; no protected file edited. The replay of decision 2 ran outside the repository from a scratch test
that was not committed: the first recording's 122 request bodies (14 record files) through the door's header and body
checks with the new rule, every top-level `output_config` holding only `effort`, 0 refusals. The real runs of
`sandbox-real-run` kept no request bodies (only door logs, usage, session copies and transcripts), so they were not
replayed. Checks, all passing: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
`cargo clippy -p cicada-agents -p cicada-sandbox --all-targets --all-features -- -D warnings`; `cargo test -p
cicada-agents --all-features` (248 passed); `cargo test -p cicada-sandbox --all-features` (254 passed); `RUSTDOCFLAGS="-D
warnings" cargo doc -p cicada-agents -p cicada-sandbox --no-deps`; `openspec validate run-effort --strict`; `cargo test
-p cicada-examples --doc` (103 passed). No E2E, as the design drops it.
