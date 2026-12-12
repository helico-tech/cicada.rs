# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (0.37.0; add to its
section). Follow `design.md`; the spec is `specs/agent-run`. Builds on `sandbox-network`, `sandbox-door-catalog` and
`sandbox-door-image` (all landed before this starts): the run's network, `Resolved.llm` and `SecretStore`, and the
image target `door` with `--listen door:8080`. `AGENTS_VERSION` rises once per release: if the unreleased version
already raised it, leave it, but regenerate the contract snapshots (`CICADA_UPDATE_CONTRACTS=true`).

- [x] 1. **The door's container.** Decision 1: `DoorContainer` hosted by `AgentRuns::door()`, under `Runs::DOOR_TYPE`
  (default `R::TYPE` and `.door`, joined at compile time in a 128-byte buffer); key the run's saved random id,
  containers `<prefix>door-<id>`; the request (run network, egress network, token, `ResolvedLlm`, time limit, no key);
  `inputs` builds `/in/door.json` and reads the secret for `/in/key`, secret files on a tmpfs owned by uid 10001, the
  spec's user `10001`; `networks`, the alias `door` and the egress network; timeout, hardening, the door limits,
  `CONTAINER_MAX_TURN`, a `stop_grace` of at least 10 s. Verify: the spec and inputs on the fake runtime (no key in the
  request or state), the `DOOR_TYPE` default, "The door's own prefix".
- [x] 2. **The secret step.** Decision 2: `AgentRuns::with_secrets`, `Setup.door`, the `secret` step right after
  `check` (the secret read and not kept, the token made and journaled), `EndReason::Door`. Verify, on virtual time with
  `TestActors`: "No key in the store" with a missing secret, no store and a store's error, each before any pool;
  "The same token on every turn"; "A run set up before the upgrade"; "A command run".
- [x] 3. **The door's steps around the agent.** Decision 2: `door` after the pools and before `start`; `doorStop`,
  `doorEnd` (at most 2 minutes, the time-out in its journaled result) and `doorRemove` after the agent, on `noEnd`
  and on cancel, `on_cancel` looking at `door` too. Verify: "The door before the agent" (the journal's order), "The
  door after the agent", "A cancel before the agent", "A door that does not end".
- [x] 4. **A door that ends by itself.** Decision 2: an end other than `stopped` fails a run whose agent did not
  complete with `door`, the door's `code`, `kind`, `message` and `logTail`, and the agent's results; `notStarted` and
  `noEnd` keep their reasons. Verify: "A door that ends by itself", and `notStarted` and `noEnd` unchanged.
- [ ] 5. **E2E.** The suite builds the `door` target; a test image `e2e/images/fake-claude` from the `claude-code`
  target as the design's Tests say; `AgentRunDockerTest` creates the labelled egress network, runs a `claudeCode` run
  with that image, inspects the door on both networks while the fake waits, checks that nothing answers on the door's
  address on the egress network (from a probe container on it), and finds the door's `204` in the outputs and nothing
  of the run left after. Verify: `CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture` (or the class's
  filter) on this Mac's Docker.
- [ ] 6. **Changelog, handoff and finishing checks.** `Added` entries and a **Breaking** line only if `Runs` or
  `RunEnd` broke. `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace
  --all-targets -- -D warnings`; `cargo test --workspace`; `bash scripts/ci/feature-builds.sh`; `openspec validate
  sandbox-door-container --strict`; the E2E class `AgentRunDockerTest`. Commit.
