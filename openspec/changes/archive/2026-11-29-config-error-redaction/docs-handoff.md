# Docs handoff for config-error-redaction

Version: 0.28.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

None that needs prose. `Config::load` of `cicada-app` reports a config file that does not parse as
`cannot read <path>: not a valid config at line <l>, column <c>` (or without the place when `toml` gives none), and no
printed form of the error quotes the file. No guide documents the old error text; the CHANGELOG has the Fixed line.
Proved by `config::tests::a_file_that_does_not_parse_gives_where_but_never_its_text` in
`crates/cicada-app/src/config.rs`.

## Blocking

None.

## Status

`cargo test -p cicada-app --all-features`, `cargo test -p cicada-examples --test docs`, `cargo fmt --all --check`,
`cargo clippy -p cicada-app --all-targets --all-features -- -D warnings` and `openspec validate config-error-redaction
--strict` pass. No prose is proposed or needed.
