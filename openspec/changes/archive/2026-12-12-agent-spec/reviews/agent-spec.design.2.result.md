Verdict: not yet

Round 1 B1 to B5 are fixed: the floors (check, `Catalog::new`, scenario); the whole JSON capped, NUL, depth 32 within `MAX_DEPTH` 64 (`runtime/limits.rs`); own enums, no `cicada-containers` (the `agent-run` proposal takes the dependency, exemption and `Unavailable`); the lower of default and maximum (scenario); the runner's names (checked against sandbox-runner decision 1 and its `runner.rs`). B6 is fixed for the rules round 1 named. `openspec validate --strict` passes.

Blocking

1. The rules added by the B2 and B5 fixes have no scenario, and the requirement omits them. Where: spec.md, "A run spec is plain JSON that checks itself" lists size, names, command, commit, checkout mount and schema only. No scenario for `spec.text` (a NUL in a key), `skill.name`/`skill.path` (`a` and `a/b`), or `Catalog::new` refusing a maximum under the floor or a mount target inside another's. Why: error paths without a scenario, B6's own point. Fix: name them in the requirement and add them to "Bad names", "Too much" and "A bad catalog"; three lines.

Notes

- Group maximum: an author in `guests` (10 min) and `devs` (no time set) gets 10 min, not the catalog's 2 h, so one more group can lower a limit. Say it is meant.
- `CatalogConfig`: say it refuses unknown fields too (a typo `memoryByte` falls back to the default silently), and that `pull` defaults to `ifMissing`.
- Mount targets: the runner makes Claude Code's config under `/tmp` (`tempfile`); a read-only mount there breaks every `claudeCode` run. Refuse it with `/in`, `/out`, `/work`.
- Skills: Claude Code reads only a folder with `SKILL.md`; refusing a skill without one is cheap.
- design.md is 115 lines against the ~80 rule.

Questions: none.

Not checked: nothing built; Docker's 6 MiB and 0.01 CPU minimums from memory only (10 ms matches `map.rs`'s `nano_cpus`); the regex cost of schemas.
