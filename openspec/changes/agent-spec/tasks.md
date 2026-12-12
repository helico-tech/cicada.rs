# Tasks

Normal lane. Version: 0.36.0 (the batch's; `sandbox-runner` opens its section, or this change does if it lands
first). Follow `design.md`; the spec is `specs/agent-spec`.

- [ ] 1. **The crate and `RunSpec`.** Decisions 1 and 2: the workspace member `crates/cicada-agents` (`missing_docs`
  as every crate), the serde types of the spec with unknown fields refused. Verify: "A command spec round-trips"
  against a fixed JSON sample, and "An unknown field".
- [ ] 2. **The spec's own check.** Decision 3, every rule in the listed order, the first refusal answered, the message
  naming the item. Verify: "Bad names", "Bad skills", "Too much", "A bad command or checkout", "A schema that does
  not compile".
- [ ] 3. **The policy's types.** Decisions 4 and 5: `RunPolicy`, `PolicyError`, `Refusal`, `Author`, `Resolved` with
  its own `MountKind` and `Pull`, serde and `#[non_exhaustive]`; the rustdoc lists the ready-made rule names. Verify:
  a JSON round trip of a `Resolved` and a `Refusal`.
- [ ] 4. **`Catalog`.** Decision 6: `CatalogConfig` (unknown fields refused, `pull` defaulting to `ifMissing`),
  `Catalog::new` with its checks, and `RunPolicy for Catalog`. Verify: "A resolved spec", "Unknown names", "A limit
  of zero", "A limit per group", "A group that lowers a limit", "A bad catalog"; and a catalog read from the TOML of
  the design (TOML as a dev-dependency only).
- [ ] 5. **Changelog, handoff and finishing checks** (ADR 0083: no gate). An `Added` entry for the crate in 0.36.0;
  `docs-handoff.md` as the design's Breakage says. Add the crate where the checks list every crate
  (`scripts/ci/dependency-trees.sh`, and the resolver's `PACKAGES` if the skill tests ask). `cargo fmt --all
  --check`; `cargo clippy --workspace --all-targets`; `cargo test -p cicada-agents`; `cargo test -p cicada-examples
  --test docs` and `--test skill`; `bash scripts/ci/dependency-trees.sh`; `cargo deny check advisories`;
  `openspec validate agent-spec --strict`. Commit.
