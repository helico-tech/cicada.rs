# Tasks

Normal lane. Version: 0.32.1. Grouped (ADR 0083): these tasks build `command-default-token` (task 1),
`command-exit-code` (task 2), `log-empty-rust-log` (task 3) and `app-command-aliases` (task 4). Follow `design.md`;
the specs are `specs/app` here and `../command-exit-code/specs/app`, `../log-empty-rust-log/specs/app` and
`../app-command-aliases/specs/app`. From Factory's asks on 0.32.0 and the code review of `app-host-command`, approved
by the owner on 2026-12-08 (L1, L2 A, L3, K1). Everything is in `crates/cicada-app`.

- [x] 1. **`CommandContext::default_token`.** Decisions 1–4: the default token after `resolve_or`, used only when no
  flag, variable or context gives a token (a context whose headers hold `Authorization` gives one); a blank one counts
  as none; `server()` unchanged; `Debug` shows `***`. Rustdoc with the warnings of decision 3 (any resolved server;
  check `server()` first; proxies by `HTTP_PROXY`/`ALL_PROXY` unless `NO_PROXY`). Verify: unit tests in
  `src/config.rs` of the order, the context with a server and no token, the context's `Authorization` header, a blank
  token and `Debug`; a `run_with` test in `tests/cli.rs` whose host command reaches a local listener with
  `Authorization: Bearer <default>`: every scenario of "A host command reaches the server as the operator commands do".
- [x] 2. **`cicada_app::Exit`.** Decisions 5–8: the public `Exit(pub u8)` with its derives, `Display` and `Error`; the
  host command path of `run_with` turns a top-level `Exit` (`error.chain().next()` downcast) into a crate-private
  marker in `AppError::Failed`; `AppError::exit_code()` gives its code; `App::run` and `App::run_async` print no
  `error:` line for it. Nothing else makes the marker: an `Exit` from a start hook, a task, `tokens_with` or
  `node_config` stays an ordinary error. Rustdoc on `Exit` (host commands only; `.into()` or `?`, not
  `anyhow::Error::msg` or a box; `.context()` makes it ordinary) and on `App::command`. Verify: `run_with` tests in
  `tests/cli.rs` and a unit test of the printing in `src/lib.rs` (a pure helper) for every scenario of "A host command
  chooses its exit code" and the MODIFIED "A host adds a command of its own".
- [ ] 3. **Blank `RUST_LOG` and blank host directives.** Decision 9: in `logging::run_filter`, a `RUST_LOG` or host
  directives that are empty after trimming count as unset. Rustdoc on `App::log_default` and `App::run`. Verify: the
  unit test `the_run_filter_takes_rust_log_else_the_host_s_directives_else_the_default` in `src/logging.rs` with
  `Some("")`, `Some("  ")` and blank host directives: every scenario of the MODIFIED "The host sets the default log
  filter".
- [ ] 4. **Aliases, rustdoc and a test.** Decisions 10–12: `command::check_hosts` refuses host command aliases equal
  to a built-in name or alias or to another host command's name or alias, a host command's subcommand flags and their
  aliases equal to a reserved flag, and argument aliases equal to a reserved flag; the built-in list carries the
  tree's aliases. The two rustdoc lines of decision 11. `nodes_types_and_health` in `tests/cli.rs` waits for the node
  row before it reads it. Verify: `host_commands_that_shadow_a_built_in_one_are_refused` in `src/command.rs` with
  every alias kind and every scenario of the MODIFIED "A host command never shadows a built-in one".
- [ ] 5. **Reference, changelog and handoffs.** `cargo test -p cicada-app --features tui cli_reference` passes with
  `docs/reference/cli.md` unchanged; if it changes, regenerate it with `CICADA_UPDATE_CLI=true`, commit it and say why
  in the report. Bump the workspace version to 0.32.1 as builder.md says, and add a `## 0.32.1 — unreleased` section
  to `CHANGELOG.md` with two Added lines (`default_token`, `Exit`) and two Fixed lines that name the behaviour changes
  of the design's Docs section. A `docs-handoff.md` in each of the four change folders, from the design's Docs section.
  No edit to `README.md`, `AGENTS.md` or the guides. Verify: `cargo test -p cicada-examples --test docs`;
  `cargo test -p cicada-examples --doc`; `cargo test -p cicada-examples --test skill`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`;
  `cargo clippy -p cicada-app --all-targets --all-features -- -D warnings`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-app --all-features`; `cargo test --workspace`; the E2E class this touches through `serve` and
  `worker`: `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture`;
  `openspec validate <change> --strict` for each of the four changes; commit.
