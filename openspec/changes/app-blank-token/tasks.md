# Tasks

Version: the unreleased one `python3 scripts/status.py` names (0.33.1 if 0.33.0 is out). Follow `design.md`.

- [x] 1. **Trim the tokens and skip blank variables in `resolve_or`** (`crates/cicada-app/src/config.rs`, decisions
  1–4). The token from `--token`, `CICADA_TOKEN` and the chosen context is trimmed, and a blank one counts as none, so
  the next source applies. A blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as unset; non-blank values and the flags
  `--server` and `--context` stay as given. Unit tests next to the existing ones: the scenarios of the `cli` delta
  (a blank variable and a blank flag fall through, a blank token and no other gives none, `" ab\n"` becomes `ab`, a
  blank server or context variable falls through to the context). Verify: `cargo test -p cicada-app --lib config`.
- [ ] 2. **Trim the host's default token** (`CommandContext::target`, decision 1) and update the rustdoc of
  `default_token` and of `CommandContext` to say that every token is trimmed and a blank one counts as none. Tests:
  `default_token("local\n")` sends `Bearer local`; a context with `token = "  "` takes the default token. Verify:
  `cargo test -p cicada-app --lib config`.
- [ ] 3. **The worker resolves the same way.** `settings::http_target` drops its own removal of blank variables and
  calls `resolve` with the environment as it is; its rustdoc still says a blank variable counts as unset. The worker's
  mode check (`worker_mode`) does not change (decision 2). Verify: the existing worker tests stay green unchanged,
  `cargo test -p cicada-app --test worker_http` and `cargo test -p cicada-app --lib settings`.
- [ ] 4. **`config set-context` stores the token trimmed**, and no token when it is blank (decision 5,
  `crates/cicada-app/src/operator.rs`). Test in `crates/cicada-app/tests/cli.rs`: `set-context dev --server
  http://dev --token "  "` writes a context without a token; one over HTTP: `CICADA_TOKEN="  "` with a context token
  `t1` reaches a server that requires `t1`. Verify: `cargo test -p cicada-app --test cli`.
- [ ] 5. **Changelog and handoff.** A Fixed entry under the unreleased version in `CHANGELOG.md` (see builder.md,
  Version), naming the tests. `docs-handoff.md` for the docs session: `docs/guide/app.md` and the upgrade guide say
  that every token is trimmed and a blank one counts as none, and that a blank `CICADA_SERVER` or `CICADA_CONTEXT`
  counts as unset for every command. No help text changes, so `docs/reference/cli.md` stays. Verify: `cargo test -p
  cicada-examples --test docs`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-app
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-app --all-features` (with the check of
  `docs/reference/cli.md`); `cargo check -p cicada-app` with each of `sqlite`, `postgres` and `tui` alone; `openspec
  validate app-blank-token --strict`; commit. E2E: the worker over HTTP takes its token this way
  (`SampleExecutorTest`, which sets `CICADA_TOKEN`); the batch gate runs the suite.
