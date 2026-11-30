Verdict: pass

Reviewed the fix commit a8b7085f, and the rebase with `git range-diff` (code commits unchanged; only the CHANGELOG entry moved under the new 0.29.0 text of container-start-reply-route).

## Blocking

None. Round 1's blocking finding is fixed: `sample-service/tests/sample_service.rs:662-686` now waits per run for `hooks_finished("boot-worker") == run`. The hook logs "Sample node <id>: hosting" only after its create, send and watch (`sample-service/src/app.rs:149`), so run 2's own hook has sent before the stop. A hook with a random id would now fail: the server hosts no types, so the second step either waits in the mailbox (the new empty-mailbox assert) or counts 2. The global subscriber cannot clash: `run_with` sets up no logging, and only `run_async` calls `init_logging`.

## Notes

1. Round 1's notes are handled: the redirect wording in the rustdoc, the handoff and the CHANGELOG matches `config.rs:234` (the worker's client follows no redirect) and the `ClientError::Http` → `Unavailable` mapping. The example uses a no-redirect client. The store test waits for the store worker's own log line. The main hook test sets `require` and checks that every request carries the token and `X-Tenant`. The design and tasks now say "three types".
2. The handoff's Status lists finishing checks from 57b5c918, before the fix commit. The batch gate re-runs them, but the line is not about the head.
3. `captured_log` uses `expect` on `set_global_default`. If a later test in that binary calls `run_async` (which runs `init_logging`), the test fails with a clear message, not silently. Fine as it is.

## Not checked

I ran only the three changed tests (the two sample tests and `an_on_start_that_creates_sends_and_watches_…`) and the `actor_api` doctest of cicada-client. All passed at a8b7085f. I did not run the full suite, clippy, fmt or E2E (no gate evidence exists for this tree yet).

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
