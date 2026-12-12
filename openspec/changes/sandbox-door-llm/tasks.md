# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (0.37.0; add to its
section). Follow `design.md`; the specs are `specs/sandbox-runner` and `specs/agent-run`. Builds on
`sandbox-door-container` (landed before this starts): the `secret` step's token and the fake `claude` image of its E2E.

- [ ] 1. **The run file and the wait.** Decisions 1 and 3: `RunFile.door: Option<DoorAccess>` (`url`, `token`), a URL
  other than `http://<host>:<port>` is `badInput`; after every `badInput` check, the wait for `GET /ready` (500 ms
  apart, each try bounded by 2 seconds with the host looked up again, the limit an argument, 5 minutes in the binary),
  `runnerFailed` with the cause at the limit, `stopped` on SIGTERM while waiting; the rustdoc of
  `Outcome::RunnerFailed` names the cause. Verify: the wait's unit tests (a short limit, a try that hangs), and in
  `tests/runner.rs` "The door becomes ready", "A stop while waiting", "A bad door URL", "No door".
- [ ] 2. **Claude Code's environment.** Decision 4: `RunContext::env_remove` applied by `run_program`; with a door,
  `ANTHROPIC_BASE_URL` and `ANTHROPIC_API_KEY` set to the door's, `ANTHROPIC_AUTH_TOKEN` and
  `CLAUDE_CODE_OAUTH_TOKEN` removed; a `command` run gets none of it. Verify: in `tests/runner.rs`, a program that
  prints its environment sees the door's URL and token, not the runner's own key variables; "A command run with a
  door".
- [ ] 3. **The agent's request.** Decision 2: `doorToken` in `AgentContainer`'s request, filled by the `start` step
  from the `secret` step's token; `inputs` writes `DoorAccess` with `http://door:8080`. The contract snapshots are
  regenerated (`CICADA_UPDATE_CONTRACTS=true`; `AGENTS_VERSION` already rose in 0.37.0). Verify, on virtual time with
  the fake runtime: "The run file names the door" with a replay, "A request saved before the upgrade", no key in the
  agent's request, environment or files.
- [ ] 4. **E2E.** The fake `claude` image sets `ANTHROPIC_API_KEY=image-key`; its script asks the door `GET /v1/models`
  with the key it sees and with another, and writes the statuses and that key to `/out`; `AgentRunDockerTest` finds
  `404`, `401` and the run's token. Verify: `CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture` (or the class's
  filter) on this Mac's Docker.
- [ ] 5. **Changelog, handoff and finishing checks.** `Added` entries; the agent images' rebuild in the 0.37.0
  summary's upgrade notes. `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy
  --workspace --all-targets -- -D warnings`; `cargo test --workspace`; `bash scripts/ci/feature-builds.sh`; `openspec
  validate sandbox-door-llm --strict`; the E2E class `AgentRunDockerTest`. Commit.
