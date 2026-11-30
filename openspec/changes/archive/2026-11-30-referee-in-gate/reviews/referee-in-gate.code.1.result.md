Verdict: fix needed

## Blocking

1. `openspec/changes/referee-in-gate/docs-handoff.md`: the handoff is incomplete for main as it is now. The branch
   is based on f617f7bf. Main's docs commit 713b7ba5 came after it and added prose that this change makes false or
   breaks. The handoff names none of it:
   - `docs/how-to/test-a-worker.md:88-90` says a Rust conformance app "does not pass `register` through the command
     line yet. The referee's own self-test runs the Rust worker with the fixture's contract and hash". Both
     statements are false after this change.
   - `AGENTS.md:25` gives `cargo test -p cicada-conformance --test self_test`. That target no longer exists, so the
     command fails.
   - The `AGENTS.md:64` map row names `tests/self_test.rs`. The handoff's section 3 only adds a binary to that row.
   - Sections 1 and 2 call the how-to "not written yet". It now exists, so they should name its sections.
   To see it: `git grep -n -i 'self.test' main -- AGENTS.md docs`.
   Fixed means: the handoff names each of these places with replacement text. No code change is needed.

## Notes

1. The derived contract works for ports: the hash is over canonical JSON, the contract is registered as text, and
   `fixtures.rs` (hash, register, messages, start-up steps) and `package-fixtures.py` (format 1, JSON) still accept it.
   One caveat: `format: uint64`/`uint32` are schemars formats, not standard JSON Schema formats. A port that compiles
   the schema with a strict validator (for example ajv in strict mode) gets an "unknown format" error. A sentence in
   handoff section 2 would cover it.
2. `app::tests` also compares the contract text, so the order of the keys counts (preserve_order). A schemars upgrade
   that reorders properties would fail this test even though the hash stays the same. The design asks for it, so this
   is fine; just be aware of it.
3. `ProbeMsg`, `ProbeState` and `pings` are public with no doc comment, on purpose: a doc comment would add a
   description to the contract. `#[doc(hidden)]` keeps `missing_docs` quiet. That is acceptable, but it is an
   exception to the AGENTS.md rule.
4. `tests/app_worker.rs`: a path with a `'` in it (target dir or temp dir) would break the single-quote quoting. This
   is unlikely in practice.
5. The clean environment is correct. `env -i` also clears HOME, so `CICADA_CONFIG` is required, not optional
   (config.rs:124). A config file that does not exist is read as empty (config.rs:59).

## Not checked

I ran no tests, gate, E2E or `cargo deny`. I did not check on Linux whether the process-group retries are enough.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
