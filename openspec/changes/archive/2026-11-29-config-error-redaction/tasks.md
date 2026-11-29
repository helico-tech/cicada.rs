# Tasks

Normal lane. Version: the one the change loop gives you (builder.md, Version). Follow `design.md`; the spec is
`specs/cli/spec.md`.

- [x] 1. **The parse error.** `Config::load` maps a `toml` error to its own error (decision 1): line and column from the
  span, counted from 1, and no source chained. Verify: the tests of the design in `config.rs`, each printed form; `cargo test -p cicada-app`.
- [x] 2. **Changelog.** A Fixed line under the unreleased heading; `docs-handoff.md` says no prose is needed. Verify:
  `cargo test -p cicada-examples --test docs`.
- [x] 3. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-app
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-app --all-features`; `openspec validate
  config-error-redaction --strict`; commit.
