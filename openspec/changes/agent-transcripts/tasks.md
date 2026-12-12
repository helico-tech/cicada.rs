# Tasks

Normal lane. Version: 0.36.3 (the batch's unreleased version; add to its section). Follow `design.md`; the spec is
`specs/agent-run`. ADR 0103 is in `docs/adr/` with its row; set its status to accepted only if the owner says so.

- [x] 1. **`EventsOnly` and the archiver.** Decisions 1 and 2: the output-store wrapper that drops `delta` stdout lines
  from appended pages and passes everything else, given to the agent container actor's `with_store` and to
  `AgentRuns::archiver(settings)`, which keeps the settings for the reader. Verify: "No delta in the store", with and
  without the archiver, on the fake runtime and `MemoryOutputStore`; `cargo test -p cicada-agents --all-features`.
- [x] 2. **The reader, ended and elsewhere.** Decision 3's `transcript`: an absent run, a run waiting for its
  container, a refused run, the ended sources in their order with their fallbacks, polling the store elsewhere, the
  skipped and dropped lines, each `seq` once. Verify: "Late viewer", "Another node", "An ended run without its
  transcript file", "Absent and refused runs", "A run waiting for its container", "A log stored by an older node", on
  virtual time.
- [x] 3. **The follow on the run's node.** `log_end`, the stored lines, the follow from the cursor, the loop after each
  end (the actor's state first, then the container's), `Unsupported`, the cap of 32, and the errors with their
  back-off. Verify: "Live on the run's node", "A host without placement", "A container that is not running yet", "A
  follow that ends while the container runs", "The container ends during a broken follow", "Errors", "Too many
  viewers", with the fake runtime's follow.
- [x] 4. **E2E, changelog, handoff and finishing checks.** A step in `AgentRunDockerTest` that reads a run's transcript
  while it runs and after it ended, run with `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e
  -- --nocapture` (the batch gate runs the whole suite). An `Added` entry. `docs-handoff.md` as the design's Breakage
  says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo test --workspace`; `cargo test -p cicada-examples --test docs` and `--test skill`;
  `openspec validate agent-transcripts --strict`. Commit.
