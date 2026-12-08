# Tasks

Normal lane. Version: 0.32.0. Grouped (ADR 0083): these tasks build `app-host-command` (tasks 1–3) and
`app-node-hooks` (tasks 4–5). Follow `design.md`; the specs are `specs/app` here and `../app-node-hooks/specs/app`.
From Factory's ask, approved by the owner on 2026-12-08 (J2); `App::local_token` was declined and is not built.
Everything is in `crates/cicada-app`.

- [ ] 1. **Host commands: builder, tree and run.** Decisions 1, 2, 4 and 5: `App::command` (the name and `about` set
  after `C::augment_args`, so the host's win; a type's `long_about` stays the long help), the host commands in the
  tree of `command::command` (also without types, after the built-in commands and before `help`), a parsed variant
  that `run_with` dispatches (`Ok` 0, `Err` 1, refused arguments 2 without calling `run`), `-o` hidden and refused
  with its own message (not `worker`'s "only its log"), and `node_command` unchanged, so `App::run` and
  `App::run_async` set up no logging or signal handler for a host command. Rustdoc on `App::command`, with a doc
  example. Verify: unit tests in `src/command.rs` and `run_with` tests in `tests/cli.rs` for every scenario of "A host
  adds a command of its own" and of the MODIFIED "A binary without types has only the operator commands", and the
  output-flag scenario.
- [ ] 2. **`CommandContext`.** Decision 3: public, next to `HttpContext`; `default_server`, `server` and `client` on
  `config::resolve` with the default as the last source; `--context`, `--server` and `--token` before or after the
  command (after wins); a `Debug` without the token or a variable. Verify: unit tests of the resolution order in
  `src/config.rs` (flag, variable, context, default; no server gives the hint), and a `run_with` test whose host
  command calls a local listener through `client`, which gets `Authorization: Bearer <t>` and the context's headers:
  the scenarios of "A host command reaches the server as the operator commands do".
- [ ] 3. **Clashes.** Decision 6: before any command line is read, exit code 2 naming the command for a built-in
  name (on the final name; `tui` and `help` included, whatever the features and types), two host commands with one
  name, and arguments of the host's type with the id, long or short flag of `--context`, `--server`, `--token`, `-o`,
  `-h`/`--help` or `-V`/`--version`. The type's own subcommands are not checked; the rustdoc says so, and says that a
  new built-in command is a break for a host using its name. Verify: tests for every scenario of "A host command
  never shadows a built-in one"; `cargo test -p cicada-app` (without `tui`) covers a host command named `tui`.
- [ ] 4. **`node_help` and `tokens_with`.** Decisions 7 and 8: the text after the help of `serve` and `worker`
  (after `worker`'s mode text); `f` called once by `serve` where `App::tokens` lines are parsed, after the opt-out
  check and before `node_config_for` and the store; never by another command or help; an error of `f` exit code 1;
  bad lines exit code 2 naming `App::tokens_with`; the last of `tokens` and `tokens_with` wins; the opt-out with it
  is the usage error of `App::tokens`, without calling `f`. Rustdoc on both, and on `App::tokens` for the last-call
  rule. Verify: tests in
  `tests/cli.rs` and `tests/app.rs` for every scenario of "The host adds to the help of serve and worker", "Only serve
  calls the host's token function" and the two MODIFIED auth requirements of `../app-node-hooks/specs/app`.
- [ ] 5. **`log_default`.** Decisions 9 and 10: the run filter takes a `RUST_LOG` that parses, else the host's
  directives, else `info,sqlx=warn`, with the cap of `log_filter`; `run_with` checks the directives at the start of
  `serve` and `worker` (exit code 2, naming `App::log_default`, before the store opens); `App::run` and
  `App::run_async` hand them to the logging only when they parse. Rustdoc on `App::log_default` and `App::run`.
  Verify: unit tests in `src/logging.rs` (the filter order, `bollard` capped) and `run_with` tests for every scenario
  of "The host sets the default log filter".
- [ ] 6. **Reference, changelog and handoffs.** `cargo test -p cicada-app --features tui cli_reference` passes with
  `docs/reference/cli.md` unchanged; if it does change, regenerate it with `CICADA_UPDATE_CLI=true`, commit it and
  say why in the report. Lines under the `0.32.0` section of `CHANGELOG.md`, Added (see builder.md, Version): one for
  `App::command` and `CommandContext`, saying that from now on a new built-in command is a breaking change for hosts
  that use its name, and one for `App::node_help`, `App::tokens_with` and `App::log_default`. A `docs-handoff.md` in
  `openspec/changes/app-host-command/` and one in `openspec/changes/app-node-hooks/`, from the design's Docs section.
  No edit to `README.md`, `AGENTS.md` or the guides. Verify: `cargo test -p cicada-examples --test docs`;
  `cargo test -p cicada-examples --doc`.
- [ ] 7. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`;
  `cargo clippy -p cicada-app --all-targets --all-features -- -D warnings`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-app --all-features`; `cargo test --workspace`; the E2E class this touches through `serve` and
  `worker`: `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture`;
  `openspec validate app-host-command --strict`; `openspec validate app-node-hooks --strict`; commit.
