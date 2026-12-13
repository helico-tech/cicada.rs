# Design

A `claudeCode` spec names a model, turns, a budget and server tools (`HarnessSpec::ClaudeCode` in
`crates/cicada-agents/src/spec.rs`, and the run file's own in `crates/cicada-sandbox/src/run_file.rs`); the runner
passes `--model` and `--max-turns` (`ClaudeCode::args` in `crates/cicada-sandbox/src/claude_code.rs`). Claude Code takes
`--effort` and sends the level as `output_config.effort`, at the top level and on its `system` messages
(`door-system-output-config`). Factory asked (its gap 3; the owner's yes on 2026-12-13). Version: the unreleased 0.39.0.

## Decisions

1. **The field.** `effort: Option<Effort>` on both `HarnessSpec::ClaudeCode`s, `Effort` an enum of `low`, `medium`,
   `high`, `xhigh` and `max` (lowercase in JSON), the levels the API's effort takes; the builder checks them against the
   pinned Claude Code's `claude --help` in the agent image first, and stops if the flag or a level is missing. The run
   copies it into the run file, and `ClaudeCode` gets `.effort()` and passes `--effort <level>` after `--max-turns`.
   Not taken: a free string, which lets a typo reach Claude Code and end the run; a catalog maximum, as the budget
   bounds what a higher level costs and a host's own policy can refuse a spec.

2. **The door checks the top-level `output_config`** (`door-system-output-config`'s design review, note 4). Today it
   is in `FIELDS` and forwarded unchecked. It gets the rule of a `system` message's: an object holding only `effort`,
   a string, or empty; anything else (`format`, `task_budget`, another key, an `effort` that is not a string, not an
   object) is refused with `field`, naming `output_config`. First the builder replays the first recording's request
   bodies through the door as `door-system-output-config` did (`/private/tmp/claude-501/s/382925752517/scratchpad/
   door-recording/`, outside the repository); any refusal the rule brings stops the build and goes to the change loop.
   Not taken: leaving it unchecked, as a key in it can change what a run costs or does.

3. **The version.** The spec's new field changes the run's contract snapshot, under `sandbox-door-command`'s raise to
   `AGENTS_VERSION` 5 in the same 0.39.0: snapshots are recorded again, no second raise. The run file writes `effort`
   only when set (`format` stays 1), so an older agent image still reads a run without it; a run with it needs this
   release's image, which the upgrade note says.

## Tests

`cicada-agents`: a spec with each level parses and a bad one fails naming the levels; the run file of a run with
`effort` names it, one without has none. `cicada-sandbox`: `ClaudeCode`'s arguments with and without `--effort`; the
runner's test of a run file with `effort`; the door's tests of the two scenarios. E2E `AgentRunDockerTest`: the fake
`claude` sees `--effort high` in its arguments.

## Breakage

**BREAKING** only through the contract snapshots, under 0.39.0's raise; `RunSpec` gains an optional field. A request
whose top-level `output_config` holds another key than `effort`, which the door forwarded before, is refused. Handoff:
the agents guide's harness fields (`effort`), the door's list of what it lets through, the upgrade note (an agent
image of this release for a run with `effort`).
