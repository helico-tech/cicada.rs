# P01 — Open version 0.41.0

Source: the release procedure (`docs/how-to/releasing.md`, Land a change). The tasks after this one change public
APIs, so the next version is a minor one.

## Change

1. Set `version = "0.41.0"` in `[workspace.package]` of the root `Cargo.toml`. Run `cargo check --workspace` so that
   `Cargo.lock` follows.
2. Set `metadata.cicada-version: 0.41.0` in `skills/cicada/SKILL.md` and `skills/actor-design/SKILL.md`, and
   `"version": "0.41.0"` in `.claude-plugin/plugin.json`.
3. Regenerate `docs/openapi.json`: `CICADA_UPDATE_OPENAPI=true cargo test -p cicada-axum --test openapi`.
4. In `CHANGELOG.md`, add above `## 0.40.2`:

   ```markdown
   ## 0.41.0 — unreleased

   ### Added

   ### Changed

   ### Fixed
   ```

   Later tasks add their lines under these three headings. The summary paragraph is written at the release.
5. Remove `http = "1"` and `tower-http = "0.7.1"` from `[workspace.dependencies]` of the root `Cargo.toml`: no crate
   uses them (the code uses `axum::http`). Check first: `git grep -nE '^(http|tower-http)\b' -- '*/Cargo.toml'` finds
   nothing outside the root.

Leave the `tag = "v…"` lines of the README alone: they change at the release.

## Done when

- [x] Every version place holds 0.41.0: `cargo test -p cicada-examples --test skill` passes.
- [x] `cargo test -p cicada-axum --test openapi` passes without the update variable.
- [x] `cargo check --workspace --all-targets` passes without the two dependencies.
- [x] `CHANGELOG.md` has the unreleased section with its three headings.

## Check

```sh
cargo check --workspace --all-targets
cargo test -p cicada-axum --test openapi
cargo test -p cicada-examples --test skill --test docs
```

## Out of scope

The README pins, a tag, a release.
