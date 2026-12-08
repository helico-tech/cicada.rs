Verdict: fix needed

## Blocking

1. **The task part of "Other host code" is untrue and untested.** The scenario in
   `openspec/changes/command-exit-code/specs/app/spec.md`, the `Exit` rustdoc (`lib.rs` ~687), the `command-exit-code`
   handoff and decision 8 all say a task's `Exit(4)` prints `error: exit code 4` and exits 1. But `node.rs:289` wraps a
   task's error, so the binary prints `error: task <name> ended before the stop: exit code 4`. After the stop it is only
   a warning, exit 0. `an_exit_from_other_host_code_is_an_ordinary_error` leaves the task out. Fixed: these texts say a
   task's `Exit` is handled like any task error (as `docs/guide/app.md` line 392 says), and either the test gets a task
   case or the WHEN drops the task. Also rename `App::node_config` to `App::node_config_for` there.

## Notes

1. Two host commands with the same `long_flag`/`short_flag` or flag alias are not refused. clap checks this only in
   debug builds, the reason decision 10 gives for names. A line for a later proposal.
2. `RUST_LOG=,` still parses into an empty filter, so it still silences the node (within the spec's "empty or only
   spaces").
3. The second half of `the_built_in_names_hold_the_aliases_of_the_tree` checks the tree against a list built from
   that same tree.
4. `CICADA_TOKEN=` counts as unset, so the default token applies; `--token ""` counts as given.

Checked and fine: only the host command path (`host_failure`) makes the private `HostExit`. The default token never
replaces a flag, variable or context token, or an `Authorization` header in any case. It is `***` in `Debug` and never
in an error. Blank `RUST_LOG` and host directives fall back as specified. Every clap alias kind is covered. The API
only gains things (`default_token`, `Exit`). Versions, CHANGELOG and openapi are right; no protected docs are touched.

## Not checked

No build, tests, `openspec validate` or E2E; clap in a release build.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
