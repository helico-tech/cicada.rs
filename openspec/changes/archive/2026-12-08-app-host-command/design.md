# Design

A host's own commands, and three hooks for the start of a node. Siblings grouped by ADR 0083: this design and its
`tasks.md` cover `app-host-command` and `app-node-hooks` (one crate, `cicada-app`, the same area: the builder of `App`
and its command line; one builder). The owner approved the asks on 2026-12-08 (J2). `App::local_token` was declined
and is not designed. No guarantee, wire format or schema changes, so no ADR. The command lines of `cicada`, `serve`
and `worker` stay as they are: a host's command line grows only by what the host adds, so the command line counts as
public API (normal lane), not as a contract change.

## Decisions: app-host-command

1. **The builder.** The type of `args` in the closure picks `C`:
   `.command("run", "Run a task file", |args: RunArgs, ctx| async move { … })`.

   ```rust
   pub fn command<C, F, Fut>(self, name: impl Into<String>, about: impl Into<String>, run: F) -> Self
   where C: clap::Args, F: FnOnce(C, CommandContext) -> Fut + Send + 'static,
         Fut: Future<Output = anyhow::Result<()>> + Send + 'static;
   ```

   The subcommand is `C::augment_args(Command::new(name)).name(name).about(about)`, in the tree also of a binary
   without types. clap's derive applies the type's `#[command(...)]` and doc comment inside `augment_args`, so the
   name and `about` are set after it: the host's win. A long help from the type's doc comment (`long_about`) stays,
   as the long help of `<name> --help`; `-h` and the top help show the host's `about`. The clash check (decision 6)
   runs on that final name. `run` is async: `App::run` already runs every command in its tokio runtime, and a client
   call is async. Not taken: a sync `run` (the host would build a second runtime, as Factory does today).
2. **Exit codes.** `Ok` gives 0. `Err` gives 1 with `error: …` on standard error, as an operator command
   (`AppError::Failed`). Arguments that `C` refuses are a usage error, 2, and `run` is not called. A panic propagates.
   Not taken: `Result<ExitCode>` (`run_with` returns `Result<(), AppError>`; Factory's `run` needs only 0 and 1).
3. **`CommandContext`**, public, next to `HttpContext`. It holds the binary's name, the environment `run_with` got,
   and `--context`, `--server` and `--token`, given before or after the command (after wins, as for `worker`).

   ```rust
   impl CommandContext {
       pub fn default_server(self, url: impl Into<String>) -> Self;
       pub fn server(&self) -> anyhow::Result<String>;
       pub fn client(&self, timeout: Duration) -> anyhow::Result<cicada_client::ActorClient>;
   }
   ```

   `server` and `client` resolve as the operator commands do (`config::resolve`): server, context and token each from
   its flag, else `CICADA_SERVER`, `CICADA_CONTEXT` or `CICADA_TOKEN`, else the config file; headers from the context.
   The host's default server comes last, only when nothing else gives one: a current context in the config file wins
   over it, as the operator's own pick. With no server at all, both return the operator commands' "no server" hint.
   `client` is `Target::client`: the token and headers on every request, the timeout on each. Resolution happens on
   each call, so a host command that never calls them never fails for want of a server. `Debug` shows no token and no
   variable. Not taken: resolving before `run` (fails commands that need no server); a public `Target` (hands out the
   token; no asker needs it); the default as a fourth argument of `App::command` (outside the approved signature); an
   output writer or `-o` format in the context (the host prints as it likes).
4. **Flags and help.** The help of a host command shows its arguments and, as global options, `--context`, `--server`
   and `--token`. `-o` is hidden and refused, as for `worker`, with a message of its own: `<name> does not take -o`,
   without `worker`'s "it prints no results, only its log". `myapp --help` lists host commands after the built-in
   ones and before `help`, in the order of the calls, with their `about`. `docs/reference/cli.md` documents the plain
   `cicada` and `myapp serve`/`worker` of an `App` with one type and no host command, so it does not change.
5. **Not a node command.** `node_command` keeps parsing without host commands, so it answers no for one. `App::run`
   and `App::run_async` then set up no logging and no signal handler, as for an operator command; Ctrl-C ends the
   process.
6. **Clashes, refused when the binary runs.** Before reading any command line, help included, `run_with` fails with
   exit code 2, naming the command, for: a host command named as a built-in one (`serve`, `worker`, each operator
   command, `tui`, `help`, whatever the features and the types); two host commands with one name; arguments of the
   host's type that use the id, long or short flag of `--context`, `--server`, `--token`, `-o`/`--output`,
   `-h`/`--help` or `-V`/`--version`. Help and version are in the list on purpose: they mean the same in every
   command. The type's own subcommands (`#[command(subcommand)]`) are not checked; clap's debug assertions are all they
   get. Reason: clap catches a duplicate only in debug builds, and a host argument with the id `server` silently
   replaces the global flag; a name must mean the same in every build. Factory's `run` has its own `--server` with a
   default today; it moves to the context's `--server` and `CommandContext::default_server` (owner, Q1), so refusing
   the clash is right. Not taken: a panic in `App::command` (`host` and the feature `tui` can come later, so the
   builder cannot know); checking only in `serve` and `worker`, as task names are (a clash breaks every command line).

   **A break for later changes.** Once this lands, a new built-in command (or a new global flag) is a breaking change
   for every host that uses its name: that binary exits 2 on every command line, `serve` included. A later change that
   adds one lists it as a break, and this change's changelog line says so.

## Decisions: app-node-hooks

7. **`App::node_help(text)`**: one text, printed after the help of `serve` and of `worker` (after `worker`'s mode text,
   a blank line between), for `-h` and `--help`. The last call wins. It is not in the top help; host commands show
   there now. Not taken: a text per command (Factory gives both the same; a host can name the command in its text).
8. **`App::tokens_with(f)`**, `f: impl FnOnce() -> anyhow::Result<String> + Send + 'static`. It acts as `App::tokens`
   with lines `serve` asks `f` for, once, where it parses `App::tokens` today: after the command line,
   `CICADA_TOKENS_FILE` and the opt-out are checked, before `node_config_for` and the store. No other command calls
   it, nor help. `--no-auth` or `CICADA_NO_AUTH=true` with it is the usage error of `App::tokens` (exit 2), without
   calling `f`. An error of `f` fails `serve` with exit code 1, as `node_config_for` does; a panic propagates. Its
   lines are checked as those of `App::tokens`, and an error names `App::tokens_with` and the line number (exit 2).
   With `host_auth` both checks run. **The last call of `tokens` or `tokens_with` wins**, as with `node_config` and
   `node_config_for`. Not taken: an error for both (a new rule where the crate has one); joining both (no asker);
   an async `f` (`node_config_for` is sync, and so is reading a file, a variable or Factory's secret store).
9. **`App::log_default(directives)`**: the directives when `RUST_LOG` is unset or does not parse, in place of
   `info,sqlx=warn`; the last call wins. The filter keeps `log_filter`'s cap on `bollard`. A `RUST_LOG` that parses
   wins, as today. A blank one is read as today: it parses, so it wins. Not taken: blank as unset (a change for every
   host, not asked).
10. **When the log filter is parsed.** At the start of `serve` and `worker` in `run_with`, next to the task names:
    directives that do not parse fail them with exit code 2 before anything starts, whatever `RUST_LOG` says, and the
    error names `App::log_default` and quotes the directives. Exit code 2 as for bad `App::tokens` lines and two tasks
    with one name: a host setting checked at the start. `run_with` still sets up no logging; `run` and `run_async`
    hand the host's directives to the logging they set up only when they parse. Operator and host commands, help and
    the version do not check them. Not taken: parsing in `log_default` (a builder cannot fail, and a panic would stop
    operator commands too); ignoring bad directives under a good `RUST_LOG` (hides the bug until the variable goes).

## Tests

Three existing requirements of `openspec/specs/app` change and are repeated whole as MODIFIED: "A binary without
types has only the operator commands" (here: plus host commands), and in `app-node-hooks` "`serve` checks scoped
bearer tokens from the host" (the last of `tokens` and `tokens_with` wins) and "`serve` requires auth unless the
operator opts out" (`tokens_with` is a fourth way). Each scenario of both deltas gets a test through `run_with` with a
literal environment, plus:

- a call through `client` to a local listener carries `Authorization: Bearer <t>` and the context's headers; a
  global flag before `run` works; a unit test of the resolution order, the default last;
- `run --help` shows the host's arguments and the three flags, not `-o`; clashes fail `--help` and `get actors`,
  also `tui` in a build without the feature and `--help` or `--version` in the host's type;
- `cli_reference` passes with `docs/reference/cli.md` unchanged;
- a unit test of the run filter: `RUST_LOG` that parses, else the host's directives, else `info,sqlx=warn`.

## Docs

No doctest, link, guarantee row or skill route breaks: the API is additive and no heading moves.
`docs/reference/cli.md` stays. Each change folder has its own `docs-handoff.md`, together covering:

- the app guide, "Run it as a binary": a host's own command (`App::command` with a clap `Args` type,
  `CommandContext::default_server`, `server` and `client`), its exit codes, no logging or signal handler,
  `node_command` answering no, and the refused names and flags; `node_help` next to `version` in "Host hooks";
- "Server and credentials": the host's default server as the last source, for host commands only;
- "Authentication": `App::tokens_with` in the table, called only by `serve`; the last of `tokens` and `tokens_with`
  wins;
- "Settings", the logging paragraph: `App::log_default`, `RUST_LOG` wins, bad directives fail `serve` and `worker`
  with exit code 2;
- `docs/architecture.md`: the `cicada-app` row (the host's commands) and the runtime row (`App::tokens_with`).

E2E: `app-node-hooks` touches the start of `serve` and `worker`, and `app-host-command` the parsing they go through.
The last task runs the class `SampleExecutorTest` (`serve` with tokens and a worker over HTTP) once for both.
