Verdict: not yet

## Blocking

1. **Decision 2 cannot be built on toml 1.2.2 (Cargo.lock).** design.md decision 2, spec requirement ("key path of the field"). `toml::de::Error` exposes only `message()` and `span()`; `keys` is private and Display prints it only when no span or input exists, which `from_str` never hits (probed: missing, unknown, wrong-type and syntax errors all carry a span). So the key path is never "known", and "what is wrong" can come only from `message()`, which quotes values (`invalid type: string "s3cret", expected a map`). Decide now: (a) line and column only. Drop decision 2, the key path from the spec and "what is wrong" from the proposal. (b) Map a `message()` prefix (`missing field`, `unknown field`, `invalid type`, other) to fixed words. I'd take (a): simplest, and the line and column point at the problem.
2. **The tests and scenarios do not fail on today's code.** design.md Tests, both spec scenarios. toml's snippet quotes only the error's own line, and `invalid type: integer 5` quotes the bad value. So `token = "s3cret"` with the error on the next line, and `token = 5` beside a header `"s3cret"`, print no `s3cret` now. Use cases that leak today (probed): `token = s3cret` (unquoted: the snippet shows the line) and `headers = "s3cret"` (the message quotes the value).

## Notes

- "not valid TOML" is wrong for a schema error (wrong type, missing field) that is valid TOML. Use something like `not a valid config`.
- Line and column: say they come from `span().start` over the text, counted from 1. `translate_position` is private, so the builder writes its own.
- `toml::de::Error`'s derived Debug holds the whole file (`input`). Dropping the source covers this, so keep "no source chained" explicit in the task.

## Owner questions

None, if (a) is taken under A1.

## Not checked

Other uses of `toml::from_str` outside `Config::load`, and the later proposals in the order beyond the names.
