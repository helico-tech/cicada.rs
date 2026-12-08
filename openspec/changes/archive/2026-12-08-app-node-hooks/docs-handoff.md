# Docs handoff for app-node-hooks

Built with its sibling `app-host-command` (ADR 0083: one design and one `tasks.md` in
`openspec/changes/app-host-command/`), which has its own handoff.

Version: 0.32.0, with the other changes of that batch. Refresh the dependency pins of `docs/how-to/install.md` once it
is published.

## What changed

- `App::node_help(text)`: one text printed after the help of `serve` and of `worker` (after `worker`'s text on its
  modes, a blank line between), for `-h` and `--help`. The top help and the help of the other commands do not show it.
  The last call wins.
- `App::tokens_with(f)`, `f: FnOnce() -> anyhow::Result<String> + Send + 'static`: acts as `App::tokens` with lines
  that only `serve` asks `f` for, synchronously and once, where it parses the lines of `App::tokens`: after the command
  line, `CICADA_TOKENS_FILE` and the opt-out are checked, before `App::node_config_for` and the store. `worker`, the
  operator commands, the host's commands, the help and the version never call it. An error of `f` fails `serve` with
  exit code 1 (`error: <its error>`); a panic propagates. Bad lines fail it with exit code 2, naming
  `App::tokens_with` and the line number, never the line's text. `--no-auth` or `CICADA_NO_AUTH=true` with it is a
  usage error (exit code 2) and `f` is not called. With `App::host_auth` both checks run. The last call of
  `App::tokens` or `App::tokens_with` wins.
- `App::log_default(directives)`: the directives of the log filter (the syntax of `RUST_LOG`) when `RUST_LOG` is unset
  or does not parse, in place of `info,sqlx=warn`, in the logging `App::run` sets up for `serve` and `worker`. A
  `RUST_LOG` that parses wins, a blank one too (it parses). The cap on `bollard` stays. Directives that do not parse
  fail `serve` and `worker` with exit code 2 before anything starts (no store is opened), also in `run_with` and
  whatever `RUST_LOG` says, with `App::log_default: the directives "<directives>" do not parse: …`. Operator and host
  commands, the help and the version do not check them. The last call wins.
- A small change to `App::tokens`: with the opt-out, the conflict is now reported before a bad line of the lines (both
  exit code 2, before the store opens).

Proof: `crates/cicada-app/tests/app.rs` (`serve_asks_the_token_function_once_and_checks_its_tokens`,
`no_other_command_asks_the_token_function`,
`the_token_function_is_not_asked_with_the_opt_out_and_its_error_or_bad_line_fails_serve`,
`the_last_call_of_tokens_or_tokens_with_wins`, `bad_log_directives_fail_serve_and_worker_before_the_store_opens`);
`tests/cli.rs` (`the_host_s_node_help_ends_the_help_of_serve_and_worker_only`,
`bad_log_directives_do_not_refuse_an_operator_or_host_command`); `tests/token_logs.rs` (the start log of the tokens of
`App::tokens_with`); the unit tests `the_run_filter_takes_rust_log_else_the_host_s_directives_else_the_default` in
`src/logging.rs` and `the_token_function_is_called_last_and_its_error_is_a_failure` in `src/settings.rs`; the doc
example of `App::tokens_with`.

## 1. node_help among the host hooks

**Where.** `docs/guide/app.md`, `Run it as a binary`, the paragraph `Host hooks.`, the sentence "`observe`,
`node_config` and `version` configure the host."

**Text.** Add `node_help`: "`observe`, `node_config`, `version` and `node_help` configure the host; `node_help(text)`
(from 0.32.0) prints a text after the help of `serve` and `worker`, such as where the host's own config comes from."

## 2. Tokens that only serve reads

**Where.** `docs/guide/app.md`, `Authentication`: a row in the table of choices, and the paragraph `Tokens.`.

**Text.** A row after `App::tokens(lines)`: `| App::tokens_with(f) | the host | as App::tokens, with lines that only
serve asks f for |`. In `Tokens.` (or after the list that ends with the last-call rule): from 0.32.0,
`App::tokens_with(f)` takes the lines from a function that only `serve` calls, once, before it opens the store, so
that `worker` and the operator commands never read the host's secret store:

```rust
let app = cicada_app::App::new().tokens_with(|| {
    // Read only by `serve`.
    Ok(std::fs::read_to_string("/etc/myapp/cicada-tokens")?)
});
```

From the doc example of `App::tokens_with` in `crates/cicada-app/src/lib.rs` (`no_run`).

An error of the function fails `serve` with exit code 1; its lines are checked as those of `App::tokens`, and a bad
line fails with exit code 2, naming `App::tokens_with` and the line number. The sentence "The last `App::tokens` call
wins." becomes "The last call of `App::tokens` or `App::tokens_with` wins." The sentence "`--no-auth` or
`CICADA_NO_AUTH=true` next to `App::tokens` or `App::host_auth()` is refused the same way" names `App::tokens_with`
too; the function is then not called.

**Caveats.** The function runs on the runtime's thread, synchronously: keep it to reading a file, a variable or a
secret store. A panic in it propagates.

## 3. The host's default log filter

**Where.** `docs/guide/app.md`, `Settings`, the logging sentences ("Logs use `tracing` on stdout, with `RUST_LOG` …").

**Text.** "(default `info,sqlx=warn`, also when `RUST_LOG` does not parse)" becomes: default the host's
`App::log_default(directives)` (from 0.32.0), else `info,sqlx=warn`, also when `RUST_LOG` does not parse. A `RUST_LOG`
that parses wins, a blank one too. Directives of `App::log_default` that do not parse fail `serve` and `worker` with
exit code 2 before the store opens, whatever `RUST_LOG` says; the error names `App::log_default`. The cap on `bollard`
stays.

## 4. The architecture's runtime row

**Where.** `docs/architecture.md`, the `Runtime` row of the decisions table ("scoped bearer tokens from the host's
`App::tokens` (ADR 0087)").

**Text.** "from the host's `App::tokens` (ADR 0087)" becomes "from the host's `App::tokens` or `App::tokens_with`,
which only `serve` calls (ADR 0087)".

## Blocking

None. The API is additive and no heading moves.

## Status

Checks run on the branch `feat/app-host-command` for both changes: `cargo fmt --all --check`, clean;
`cargo clippy -p cicada-app --all-targets --all-features -- -D warnings` and `cargo clippy --workspace --all-targets`,
clean; `cargo test -p cicada-app --all-features` with `CICADA_PG_URL` (280 passed, 0 failed); `cargo test --workspace`
with `CICADA_PG_URL` (4192 passed, 0 failed); `cargo test -p cicada-app --features tui cli_reference`, passed with
`docs/reference/cli.md` unchanged; `cargo test -p cicada-examples --doc` (67 passed), `--test docs` (11 passed) and
`--test skill` (18 passed); `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e` (7 passed);
`openspec validate app-host-command --strict` and `openspec validate app-node-hooks --strict`, valid. All prose above
is proposed text; none is written yet.
