# Design

`Config::load` in `crates/cicada-app/src/config.rs` wraps `toml::from_str`'s error with `with_context`. The `toml`
error's text quotes the offending line (with a caret under it), and its message can quote a value (`invalid type:
string "…", expected …`). Printed with `{:#}` or `{:?}`, as the worker and the operator commands do, a token in the
config file can reach a log. The owner's standing autonomy for Factory's line (A1) covers these picks.

## Decisions

1. **A parse error keeps only where.** `load` maps a `toml` error (1.2.2) to its own error: `cannot read <path>: not a
   valid config at line <l>, column <c>`, with line and column counted from 1 and worked out from the error's span
   (`Error::span()`, which every error of `toml::from_str` has) over the file's text. No source error is chained: a
   `toml` error printed with `{:?}` contains the whole file. An error without a span says `not a valid config` alone.
   Not taken: what is wrong in words (design review 1). `toml` 1.2.2 keeps the key path private, and its only other
   public part, `message()`, can quote a value (`invalid type: string "s3cret"`); mapping its first words to fixed text
   would be brittle. Line and column already point at the problem.
2. **The other config errors stay.** Read, follow, create and write errors name the path and the OS error, which holds
   no file content. The header errors name the header, never its value; the token error says `invalid token`.
3. **No ADR, no other change.** The file's format, commands and locking are unchanged.

## Tests

In `config.rs`, two files that leak today (design review 1): `token = s3cret` (unquoted, so `toml` quotes the line)
and `headers = "s3cret"` (the message quotes the value). The error names the path, the line and the column, and none
of `{}`, `{:#}` and `{:?}` contains `s3cret`.

## Docs this breaks

None. No handoff prose is needed beyond one sentence in the CHANGELOG (Fixed).
