# Design

A `claudeCode` spec names a model, turns, a budget and server tools (`HarnessSpec::ClaudeCode` in
`crates/cicada-agents/src/spec.rs`, and the run file's own in `crates/cicada-sandbox/src/run_file.rs`); the runner
passes `--model` and `--max-turns` (`ClaudeCode::args` in `crates/cicada-sandbox/src/claude_code.rs`). Claude Code takes
`--effort` and sends the level as `output_config.effort`, at the top level and on its `system` messages
(`door-system-output-config`). Factory asked (its gap 3; the owner's yes on 2026-12-13). Version: the unreleased 0.39.0.

## Decisions

1. **The field.** `effort: Option<Effort>` on both `HarnessSpec::ClaudeCode`s, `Effort` an enum of `low`, `medium`,
   `high`, `xhigh` and `max` (lowercase in JSON), the levels the API's effort takes, and those Claude Code 2.1.346, the
   pinned version, lists for `--effort` in its `--help` (checked by the design review, note 1). The run
   copies it into the run file, and `ClaudeCode` gets `.effort()` and passes `--effort <level>` after `--max-turns`.
   Two enums, one in each crate, mapped where the run writes its run file (`container.rs`), as `PatchState` is:
   `cicada-sandbox` has `schemars` only for its tests, and the agents' spec needs its schema (note 2). Not taken: a
   free string, which lets a typo reach Claude Code and end the run; a catalog maximum, as the budget bounds what a
   higher level costs and a host's own policy can refuse a spec.

2. **The door checks the top-level `output_config`** (`door-system-output-config`'s design review, note 4). Today it is
   in `FIELDS` and forwarded unchecked. It gets the rule of a `system` message's: an object holding only `effort`, a
   string, or empty; anything else (`format`, `task_budget`, another key, an `effort` that is not a string, not an
   object) is refused with `field`, naming `output_config`. First the builder replays the request bodies of the first
   recording (`/private/tmp/claude-501/s/382925752517/scratchpad/door-recording/`) and of `sandbox-real-run`'s real runs
   (their scratch folder, which its `recording.md` names), outside the repository, through the door as
   `door-system-output-config` did; any refusal the rule brings stops the build and goes to the change loop. Without
   either recording the build goes on without it and says so (note 5). Not taken: leaving it unchecked, as a key in it
   can change what a run costs or does.

3. **The version.** The spec's new field changes the run's contract snapshot, under `sandbox-door-command`'s raise to
   `AGENTS_VERSION` 5 in the same 0.39.0: the snapshot check refuses a change at the same version even when updating,
   so the builder puts the snapshots back as they were before the raise and records them again, as `door-outputs-end`
   did; no second raise. The change loop holds 0.39.0 until this change and `door-subscription-token` have landed (as
   promised to Factory); if a release came between, this change would raise to 6 (note 3). The run file writes `effort`
   only when set (`format` stays 1), so an older agent image still reads a run without it; a run with it needs this
   release's image, which the upgrade note says.

## Tests

`cicada-agents`: a spec with each level parses and a bad one fails naming the levels; the run file of a run with
`effort` names it, one without has none. `cicada-sandbox`: `ClaudeCode`'s arguments with and without `--effort`; the
runner's test of a run file with `effort`; the door's tests of the two scenarios. No E2E: the fake `claude` ignores its
arguments, and the runner's tests already read the arguments Claude Code gets (`args.txt`; note 4).

## Breakage

**BREAKING** in three ways (round 1, B1): the contract snapshots, under 0.39.0's raise; the Rust API, as both
`HarnessSpec::ClaudeCode` variants gain a field, so a host's struct literal or a pattern without `..` stops compiling
(the variant is not `#[non_exhaustive]`, as the crates' own tests show); and the door, which refuses a top-level
`output_config` that is not an object or holds another key than a string `effort`, which it forwarded before. Handoff:
the agents guide's harness fields (`effort`), the door's list of what it lets through, the upgrade note (the three
breaks, and an agent image of this release for a run with `effort`).

## Design review

Round 1 (`run-effort.design.1`, not yet): B1 the breaks named, the Rust API's and the door's. Notes taken: the levels
checked against the pinned Claude Code, two enums, the snapshots put back and the release held, no E2E, the real
runs' recording replayed too and the requirement's wording. No second round: the fix is text.
