Verdict: fix needed

Scope reviewed: 719456b1..a64edef3 only.

## Blocking

1. The scenario "A short token" has no test that proves it. `crates/cicada-app/tests/app.rs:797` sends `WORKER_TOKEN[..31]`, but that token's hash is not in the file, so the request gets 401 as an unknown token anyway. If you delete the length check at `tokens.rs:190`, every test still passes. Fixed means a 31-character token whose hash IS listed gets `401`. This can be a socket case or a unit test of `bearer_token`/`check`.

2. The `serve` summary (`command.rs:49`, which also goes into `docs/reference/cli.md`) and the `serve --token` error (`command.rs:134`) still say `serve` "has no authentication of its own", and the error points to `App::http`. That is now false about a security property, and it sends users away from `--tokens-file`. Not acceptable as a later follow-up: no follow-up change is filed, and a fix round is needed anyway. Fixed means: a MODIFIED delta in `openspec/changes/server-token-scopes/specs/app/spec.md` for the scenario "An operator flag on `serve`". It still refuses `--token`, as ADR 0042/0087 require, and the error names `--tokens-file`. Also: both strings updated, the test at `command.rs:289` updated, `cli.md` regenerated, and the handoff line corrected.

## Notes

- `lib.rs:195`: a doc-comment line of about 190 columns (rustfmt does not wrap comments).
- Axum answers `HEAD` on GET routes. `HEAD /health` gets 401 when the check is on, so a probe that uses HEAD fails. Consider adding `(HEAD, "/health")` to `OPEN_ROUTES`.
- The suffix test proves there is no clash among the API's own templates. A host prefix could still join with one to form a worker template (prefix `/actors/{type}/{key}` + `GET /messages`). This is harmless today because the method differs. Worth one comment on `needs`.
- "No file": only the non-loopback warning is checked. The loopback `info` "API token check off" is never checked.

## Checked and fine

Route table against the design. Fail-closed for no match, 405 and HEAD. Constant-time compare across all entries. Problem details and log lines carry only static text and the path (the TRACE-level log test agrees). Exit code 2 before the store opens. Handoff, CHANGELOG, versions, ADR row.

## Not checked

I ran no tests or E2E. I did not review the base commits (`actor-system-trait`).

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
