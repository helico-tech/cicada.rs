# Tasks

Normal lane. Version: 0.36.1 (the batch's unreleased version; add to its section, which `sqlite-open-race` opens).
Follow `design.md`; the spec is `specs/cli`.

- [ ] 1. **The command and the walk.** Decisions 1 and 2: `Get::Tree` with `--max` and `--root`, the depth-first read
  (pages asking for what is left, reading stopped at `--max`, at most 8 actor reads at once, a gone child), then the
  table print with branches, labels that differ in name order, the stop line and exit 0. Verify: "A tree of three
  levels", "The limit", "An absent actor", "A gone child" against a served app.
- [ ] 2. **`--root`.** Decision 3: the walk up (64 steps, a gone parent), the path to the given actor read first,
  the `◀` mark. Verify: "From the root".
- [ ] 3. **JSON and YAML, and the finding.** Decision 4's nested object with `gone`, `given` and `stopped`; decision 5,
  `Cli::check`'s usage error with the host's command name, with a test. Verify: "JSON".
- [ ] 4. **Reference, changelog, handoff and finishing checks.** `CICADA_UPDATE_CLI=true cargo test -p cicada-app
  --features tui` to rewrite `docs/reference/cli.md`; an `Added` entry; `docs-handoff.md` as the design's Breakage
  says, with the example. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo test -p cicada-app --all-features`; `cargo check -p cicada-app` with `sqlite`, `postgres` and `tui` alone;
  `cargo test -p cicada-examples --test docs` and `--test skill`; `openspec validate actor-tree --strict`. Commit.
