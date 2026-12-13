# Tasks

Normal lane, `Release: now`. Version 0.38.1: nothing is unreleased, so open `## 0.38.1 — unreleased` with a summary and
raise every version place to 0.38.1. Follow `design.md`; the spec is `specs/sandbox-door`.

- [ ] 1. **The replay.** Decision 2: run the door's request check over every request body of the first recording, with
  the betas and server tools of its runs, from a scratch test that is not committed; never copy a raw record into the
  repository. Any refusal other than a `system` message's `output_config`: stop and report it (decision 2). Verify: the
  count of bodies checked and of refusals by key.
- [ ] 2. **The rule.** Decision 1 in `check_message`, with its rustdoc. Verify: the replay of task 1 passes every body.
- [ ] 3. **Tests.** Decision 3: Claude Code's shape passes, `{}` passes, each refused form answers 403 naming
  `output_config`. Verify: `cargo test -p cicada-sandbox --all-features`.
- [ ] 4. **Changelog, handoff and finishing checks.** The 0.38.1 section (a `Fixed` entry: every Claude Code run failed
  at the door since 0.37.0); `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy
  --workspace --all-targets -- -D warnings`; `cargo test -p cicada-sandbox --all-features`; `RUSTDOCFLAGS="-D
  warnings" cargo doc -p cicada-sandbox --no-deps`; `openspec validate door-system-output-config --strict`; E2E class
  `AgentRunDockerTest`. Commit.
