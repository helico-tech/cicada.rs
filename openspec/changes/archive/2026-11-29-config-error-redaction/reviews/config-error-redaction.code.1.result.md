Verdict: pass

## Blocking findings

None.

- Tasks: all three ticked; the work is in 1fd8e5e2 and 8a974453.
- Spec: both scenarios (`token = s3cret`, `headers = "s3cret"`) are covered by
  `config::tests::a_file_that_does_not_parse_gives_where_but_never_its_text`, which checks the path, the line and column,
  and the absence of `s3cret` in `{}`, `{:#}` and `{:?}`.
- Code matches design decision 1: `Config::load` maps the `toml` error by its span, chains no source (`anyhow!`, not
  `with_context`), and has a span-less fallback. Read/IO errors are unchanged (decision 2). The only other
  `toml::from_str` in the crate is test setup (config.rs:265).
- Rules: `Fixed` line under `0.28.1 — unreleased`; version 0.28.1 in Cargo.toml, both skills and plugin.json (unchanged,
  already set at base); the new private helper has a doc comment; no protected docs touched. `docs-handoff.md` is
  present, true to the code, and says no prose is needed, as the design said.

## Notes

1. `line_and_column` (config.rs:108) falls back to the whole text when `offset` is not a char boundary, which would give
   the last line silently. `toml` spans are always on boundaries, so this is harmless; a `debug_assert!` or a comment
   would make the intent clear.
2. `line_and_column_count_from_one` is a good extra; one case for an offset past the end of the text (EOF errors) would
   pin the fallback path too.

## Not checked

I did not run any test or the gate (the builder's report lists fmt, clippy, `cargo test -p cicada-app --all-features`,
the docs test and `openspec validate --strict`). I worked out the expected line/column values in the test by hand and did
not run them. I did not check other `toml` error kinds than the two in the spec.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
