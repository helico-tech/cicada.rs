# Tasks

Normal lane. Version: 0.36.2 (nothing is unreleased; raise the patch number). Follow `design.md`; the spec is
`specs/container-runtime`.

- [x] 1. **The fused follow and the rustdoc.** Decisions 1 and 2 in `crates/cicada-containers` (`docker/mod.rs`, the
  trait's `follow_logs` rustdoc in `runtime.rs`, `error.rs`, `fake.rs`). Verify: the fake's existing end test checks
  `Ready(None)` ("Reading an ended follow again"); `cargo test -p cicada-containers --all-features`.
- [x] 2. **E2E, changelog and finishing checks.** Decision 3's reads after the end in the two steps of
  `ContainerDockerTest`, run with `CICADA_E2E=1 CICADA_E2E_ONLY=ContainerDockerTest cargo test -p cicada-e2e --
  --nocapture`. A `## 0.36.2 — unreleased` section with a one-line summary and a `Fixed` entry; the version in
  `Cargo.toml`, both skills' `metadata.cicada-version` and `.claude-plugin/plugin.json`; `CICADA_UPDATE_OPENAPI=true cargo test -p cicada-axum --test openapi` rewrites
  `docs/openapi.json`, committed with `Cargo.lock`. `cargo fmt --all --check`;
  `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test -p cicada-examples --test docs` and
  `--test skill`; `openspec validate container-follow-fixes --strict`. A `docs-handoff.md` that says no prose is
  needed. Commit.
