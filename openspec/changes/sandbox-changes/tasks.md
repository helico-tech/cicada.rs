# Tasks

Normal lane. Version: the batch's unreleased version (`python3 scripts/status.py`'s `release:` line names it; add to its
section). Follow `design.md`; the specs are `specs/agent-spec`, `specs/sandbox-runner`, `specs/agent-run` and
`specs/sandbox-mcp`. ADR 0105 is in `docs/adr/` with its row; set its status to accepted only if the owner says so.

- [x] 1. **The spec and the run file.** Decision 1: `RunSpec.changes` with the refusal `changes.checkout` in the
  check's order; `RunFile.changes` with `maxBytes`; `AGENTS_VERSION` raised by one unless `agent-inputs` raised it in
  the same unreleased batch; the runner's `badInput` for `changes` without a checkout. Regenerate the contracts
  (`CICADA_UPDATE_CONTRACTS=true`). Verify: "Changes without a checkout" (both).
- [x] 2. **The checkout reads files as the step does.** Decision 3's second part: the checkout's git with the cleared
  environment, its trust of the mirror on its command line; the commit resolved to its full id before the program.
  Verify: "A filter of the image", "A short commit id".
- [x] 3. **The step.** Decisions 2 to 5: when it runs, the bare clone, `read-tree`, `add -A`, `diff --cached
  --binary`, each git in a process group of its own with the cleared environment, the 60 seconds, the patch capped
  while read and written outside `/out`, `error` cut at 1 KiB, the second kill as process 1, the move into
  `/out/changes/`, the record in `end.json`. Verify: "Committed and loose changes", "Nothing changed", "Too large",
  "The agent's repository is not read", "A broken repository", "The step fails", "A long error", "A step that does
  not end", "A new ignored file", "A process started during the step", "A stopped run", "A stop during the step", "A
  tracked file that `.gitignore` matches", "A detached process", with `tests/runner.rs`.
- [x] 4. **The node.** Decisions 6 and 7: `RunEnd.changes` from a trusted end only, `lost` when the store lacks the
  patch, the copy's room. Verify: "The changes in the answer", "A forged record", "Room for the patch", on the fake
  runtime.
- [x] 5. **`sandbox-mcp`'s notes.** Decision 8: the rustdoc, each problem cut at 1 KiB, the top-level `id` of a line too
  deep. Verify: "A large wrong value", "A request nested too deep".
- [x] 6. **E2E, changelog, handoff and finishing checks.** The `AgentRunDockerTest` step of the Breakage section, run
  with `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e -- --nocapture` (the batch gate runs
  the whole suite). An `Added` entry, and a `Changed` one for the checkout without the image's git config.
  `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets
  -- -D warnings`; `cargo test --workspace`; `cargo test -p cicada-sandbox --all-features`; `cargo test -p
  cicada-examples --test docs` and `--test skill`; `docker build --target sandbox -f images/agent/Dockerfile .`;
  `openspec validate sandbox-changes --strict`. Commit.
