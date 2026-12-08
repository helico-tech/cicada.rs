# Tasks

Normal lane. Version: 0.32.0. Follow `design.md`; the spec is `specs/container-outputs`. From Factory's ask of
2026-12-08 (owner: J1, J1b A).

- [x] 1. **The store.** Decisions 1 to 5, 7 and 8 in `crates/cicada-containers/src/outputs/folder.rs`, exported from
  the crate root without a feature: `FolderOutputStore` with `new`, `folder` and the seven `OutputStore` methods on the
  layout (safe name, `logs.ndjson`, `files.json`, `blobs/`, `tmp/`), whole and synced writes, the 64 process-wide
  locks, and the errors. Rustdoc: the layout is stable; one process writes a root (one node, or every writer pinned to
  the node that has it; no root shared by several nodes), the exception to the `OutputStore` promise. Verify:
  `cargo test -p cicada-containers --lib outputs::folder` with the design's tests: `check_output_store` twice beside
  another container, a hand-written folder under `factory-run-a-1-e5c22f7387526946` read back, the safe-name vectors
  and a 200-character name, `folder("../x")` is `Invalid`, case kept apart, a cut-off append, an equal and a replaced
  `put_file`, a damaged index and the hash `../x`, a missing root, and two `new(root)` values whose parallel appends
  with one `after` give one `Conflict`.
- [x] 2. **Retention.** Decisions 6 and 7: `with_retention_days(NonZeroU32)` and `expire()`, with rustdoc (for
  outputs the actor's `output_retention` never removes; call it from an `App::task` in the writing process; a container
  quiet for `days` loses its outputs). Verify: `cargo test -p cicada-containers --lib outputs::folder` with file times
  set back by `File::set_modified`: 31 days with 30 removes and `expire` gives 1, 29 keeps; a file, a link and a folder
  `notes` in `containers/` stay; no retention removes nothing; a missing `containers/` gives 0; a folder with only
  `tmp/` counts by its own time (`#[cfg(unix)]`).
- [ ] 3. **Changelog and handoff.** An Added line under `## 0.32.0 — unreleased` in `CHANGELOG.md` (start the section
  if it is not there; see builder.md, Version), naming the tests that cover it; `docs-handoff.md` from the design's
  Docs section. No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo check -p cicada-containers` (no features); `cargo test -p cicada-containers --all-features`;
  `cargo test --workspace`; `openspec validate folder-output-store --strict`; commit.
