Verdict: pass

## Blocking findings

None.

Checked at c427d1d7 against base 0732493c: all six tasks are ticked and their work is in the diff. Every spec scenario has a test: the conformance module `label_filter.rs` on every backend, the runtime tests in `labels.rs`, the HTTP test in `api.rs` (both listings, the header, the 400 cases), the client stub test, and the CLI tests (exit 2 and exit 1). The SQLite JSON path is bound, not formatted, and its bind order matches the placeholders; the PostgreSQL `$5` is bound only when labels are given. Migration 12 is appended on both stores, with upgrade tests. Public items have doc comments, `docs/openapi.json` and `docs/reference/cli.md` are regenerated, and the version is 0.34.0 in `Cargo.toml`, both skills and `plugin.json`. No protected docs are edited, and the handoff matches the code (`ClientError::Api` for a 400, `ClientError::Body` for a missing header).

## Notes

1. `crates/cicada-app/src/cli.rs` `Cli::check`: it builds its error from `Cli::command()`, not from the command `command::parse` built. So the usage line of that error probably names `cicada`, not the host binary's program name. This is cosmetic. Building the error from the parse-time command would fix it.
2. `create actor` with more than 16 labels used to fail at the server (400, exit 1). It is now a usage error (exit 2). The CHANGELOG "Changed" line for `create actor` and handoff section 3 mention only "a name given twice".
3. `ActorFilter::matches` checks the prefix again after `prefix_rows` has already applied it. This is harmless.
4. The fuzz comparison (`tests/fuzz/compare.rs`) still lists by prefix only. A label-filter step would compare the backends on random data. Nice to have; the conformance suite already covers the behaviour.

## Not checked

I ran no tests, builds, clippy or E2E: I relied on the builder's report. I did not look at PostgreSQL query plans, so I have not confirmed that the GIN index is used. I did not render the clap error text from note 1.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
