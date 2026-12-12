Verdict: not yet

Blocking

1. Zero limits mean none (design 6). Docker reads `memoryBytes`/`cpuMillis` 0 as unlimited, and 0 is "at most the maximum". Refuse 0 (memory under Docker's 6 MiB too) in the check and `Catalog::new`.
2. State rules missed (design 3). State refuses NUL in strings and keys and depth over 64 (`runtime/limits.rs`); the 256 KiB skips `outputSchema`, `argv`, `model` and names. It passes, then fails in `agent-run`. Cap the whole JSON, refuse NUL, cap schema depth.
3. `cicada-containers` (design 1). `MountKind`/`PullPolicy` have no serde, so `CatalogConfig` and `Resolved` cannot hold them; ADR 0056 and architecture.md forbid a library crate depending on it; `dependency-trees.sh` fails as written. Simplest: own serde enums, no dependency; `agent-run` brings it with the ADR amendment and exemption.
4. Group maximum under the default (design 6): only the catalog's maximum is checked against it. Refuse at `Catalog::new`, or take the lower.
5. Names vs the runner's `/in` (sandbox-runner decision 1): inputs `run.json`, `instructions`, `skills` clash; non-`.md` instructions are ignored; skill files `a` and `a/b` fail at start. Refuse them.
6. Rules and scenarios: the self-check's rule names are unlisted; "a rule that names the input's name" reads two ways. No scenario for unknown fields (serde error or rule?), empty argv, bad commit, unlisted checkout mount, bad schema, `mount.unknown`, default over maximum.

Notes

- The proposal's "To decide" is decided.
- "The run retries" `Unavailable` decides `agent-run` (ADR 0097: no retries). Make public types `#[non_exhaustive]`.
- Mount targets: also not above (`/`), none nested, normalised.
- Breakage misses the resolver's `PACKAGES` and SKILL.md's crate list; "agents guide" clashes with `docs/agents.md`.
- First refusal only, in which order? `agent-inputs` makes inputs text-or-reference: shape it now?

Questions

- Q1: Images and mounts per group, or a host's own policy?

Not checked: nothing built; Docker's 6 MiB minimum; regex cost of schemas.
