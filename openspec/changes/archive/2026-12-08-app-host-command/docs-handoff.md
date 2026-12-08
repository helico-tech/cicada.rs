# Docs handoff for app-host-command

Covers `app-host-command`; its grouped sibling `app-node-hooks` has its own handoff (ADR 0083, one design, one
builder).

Version: 0.32.0, with the other changes of that batch. Refresh the dependency pins of `docs/how-to/install.md` once it
is published.

## What changed

- `App::command(name, about, run)` adds a command of the host next to the built-in ones, also in a binary without
  types. The type of the closure's arguments, a `clap::Args`, parses the command's arguments:
  `.command("run", "Run a task file", |args: RunArgs, ctx| async move { … })`. `run` is async and gets the parsed
  arguments and a `CommandContext`.
- Exit codes: `Ok` 0; `Err` 1, printed as `error: …`; arguments the type refuses are a usage error, 2, and `run` is not
  called. A panic propagates.
- `CommandContext` (public, `cicada_app::CommandContext`): `default_server(url)`, `server()` and `client(timeout)`.
  The server, context and token resolve as for the operator commands: each from `--server`, `--context` or `--token`
  (before or after the command; the one after it wins), else `CICADA_SERVER`, `CICADA_CONTEXT` or `CICADA_TOKEN`, else
  the config file, with the context's headers. The host's default server comes last, only when none of them gives a
  server: a current context of the config file wins over it. With no server at all both fail with the operator
  commands' hint (`no server: pass --server, set CICADA_SERVER, or add a context with `myapp config set-context``).
  `client` sends the token as `Authorization: Bearer <token>` and the headers on every request, with the timeout on
  each. They resolve on each call, so a command that never calls them never fails for want of a server. Its `Debug`
  shows no token and no variable.
- Help: `myapp --help` lists host commands after the built-in ones and before `help`, in the order of the calls, with
  the host's `about`. The host's `name` and `about` win over the type's `#[command(name, about)]`; a long help from the
  type's doc comment stays the long help of `<name> --help`. `<name> --help` shows the type's arguments and, as global
  options, `--context`, `--server` and `--token`; `-o` is hidden and refused with `<name> does not take -o`.
- Not a node command: `cicada_app::node_command` answers no for a host command, so `App::run` and `App::run_async` set
  up no logging and no signal handler for it; Ctrl-C ends the process.
- Refused names and flags: before reading any command line (help and version included), the binary fails with exit
  code 2, naming the command, for a host command named as a built-in one (`serve`, `worker`, every operator command,
  `tui`, `help`, whatever the features and the types), two host commands with one name, and arguments of the host's
  type that use the id, long or short flag of `--context`, `--server`, `--token`, `-o`/`--output`, `-h`/`--help` or
  `-V`/`--version`. The type's own subcommands are not checked.
- `docs/reference/cli.md` does not change: it documents the plain `cicada` and `myapp serve`/`worker` without host
  commands.

Proof: the host command tests of `crates/cicada-app/tests/cli.rs` (from
`a_host_command_runs_with_its_arguments_and_its_result_is_the_exit_code` to
`a_host_command_that_shadows_a_built_in_one_fails_every_command_line`); the unit tests of `crates/cicada-app/src/command.rs`
(from `the_trees_with_host_commands_are_consistent` to `host_commands_that_shadow_a_built_in_one_are_refused`) and of
`src/config.rs` (`the_host_s_default_server_comes_after_the_flag_the_variable_and_the_context`,
`a_command_context_resolves_on_each_call_and_hides_its_token`); the doc example of `App::command`.

## 1. A command of the host

**Where.** `docs/guide/app.md`, `Run it as a binary`, after the paragraph `Host hooks.` (or as a paragraph of its own,
for example **Commands of the host.**, before `Background tasks.`).

**Text.** From 0.32.0 a host adds commands of its own with `App::command`, also in a binary without types: a `run`
that starts a run and follows it, for example. A `clap::Args` type parses the command's arguments, and `run` gets them
and a `CommandContext`, which finds the server, token and headers as the operator commands do.

```rust
use std::time::Duration;

/// Starts a run of a task file and follows it.
#[derive(clap::Args)]
struct RunArgs {
    /// The task file.
    file: std::path::PathBuf,
}

fn main() -> std::process::ExitCode {
    cicada_app::App::new()
        .command("run", "Run a task file", |args: RunArgs, ctx| async move {
            let client = ctx.default_server("http://127.0.0.1:8080").client(Duration::from_secs(30))?;
            anyhow::ensure!(client.health().await?, "the node is not healthy");
            println!("running {}", args.file.display());
            Ok(())
        })
        .run()
}
```

From the doc example of `App::command` in `crates/cicada-app/src/lib.rs`. As a guide doctest it is `no_run` and
needs `clap` (with `derive`) and `anyhow` in `cicada-examples`' dependencies, or the host's type from `examples/`.

`Ok` exits 0, `Err` 1 (`error: …`), arguments the type refuses 2 without calling `run`. `myapp --help` lists the
command after the built-in ones, with the host's `about`; `myapp run --help` shows its arguments and `--context`,
`--server` and `--token`, which it takes before or after the command. It refuses `-o`. A host command is no node
command: `node_command` answers no, and `run` sets up no logging and no signal handler for it, so Ctrl-C ends the
process.

**Caveats.**
- A host command named as a built-in one (`serve`, `worker`, any operator command, `tui`, `help`, whatever the
  features), two with one name, or a type whose arguments use `--context`, `--server`, `--token`, `-o`/`--output`,
  `-h`/`--help` or `-V`/`--version` make every command line of the binary fail with exit code 2, `serve` included.
  A flag such as `--server` belongs to the context: use `CommandContext::default_server` for a default.
- The subcommands of the host's type are not checked.
- A built-in command or global flag that a later version adds breaks a host that uses its name: that binary then exits
  2 on every command line. Such a version lists it as a breaking change.

## 2. The host's default server

**Where.** `docs/guide/app.md`, `Server and credentials`, after the table.

**Text.** In a host command, `CommandContext::default_server(url)` adds a last source for the server: it applies only
when neither `--server`, `CICADA_SERVER` nor a context (named or the config's current one) gives one. The operator
commands have no default. `server()` and `client(timeout)` resolve on each call; with no server at all they fail with
the hint above.

## 3. The architecture row of cicada-app

**Where.** `docs/architecture.md`, the `cicada-app` row of the crate table.

**Text.** After "and the operator commands, which go over HTTP through `cicada-client`", add: ", plus the host's own
commands (`App::command`, a `clap::Args` type and a `CommandContext` that resolves the server as the operator commands
do)".

## Blocking

None. The API is additive and no heading moves: `cargo test -p cicada-examples --doc`, `--test docs` and
`--test skill` pass unchanged, and `cargo test -p cicada-app --features tui cli_reference` passes with
`docs/reference/cli.md` unchanged.

## Status

See the Status of `openspec/changes/app-node-hooks/docs-handoff.md` for the checks of the grouped build. All prose
above is proposed text; none is written yet.
