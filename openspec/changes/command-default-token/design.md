# Design

Four fixes and small additions to `cicada-app` that Factory and the code review of `app-host-command` found on
0.32.0. Siblings grouped by ADR 0083: this design and its `tasks.md` cover `command-default-token`,
`command-exit-code`, `log-empty-rust-log` and `app-command-aliases` (one crate, `cicada-app`, the same area: host
commands and the start of `serve` and `worker`; one builder). The owner approved the asks on 2026-12-08 (L1, L2 A,
L3). No guarantee, wire format or schema changes, so no ADR. Version 0.32.1, a patch: two additive APIs and two fixes.

## Decisions: command-default-token

1. **`CommandContext::default_token(self, token: impl Into<String>) -> Self`**, next to `default_server`. It is the
   token only when no `--token`, `CICADA_TOKEN` or context gives one. A context that gives a server but no token takes
   the default token. The token is resolved apart from the server: `server()` is unaffected, and the default token
   goes with whatever server resolves. A context whose headers hold `Authorization` gives a token: the default never
   replaces the operator's own header (`Target::headers` inserts the token over the headers). Reason: Factory needs a
   token for a local node when the operator gave none,
   and the target is private. The context applies it after `resolve_or` (`target.token.or(default)`); `resolve` and
   the operator commands do not change.
2. **A blank default token** (empty after trimming) counts as no token: the request goes without one, as with no
   default. A non-blank one is sent as given. Reason: a token file read into an empty string must not send
   `Bearer `. Not taken: refusing it (a builder cannot fail).
3. **Secrecy.** `Debug` shows it as `***`. The rustdoc warns that it goes to whatever server resolves (a flag,
   a variable or a context can name another host), so a host whose token belongs to one server checks `server()`
   first; Factory checks for loopback. It also says that a loopback request goes through a proxy named by
   `HTTP_PROXY` or `ALL_PROXY` unless `NO_PROXY` covers the host (reqwest's default), as for the operator commands.
   `server()` and `client()` each read the config file; a file changed between the two calls is accepted.
4. Not taken: a closure `default_token_with(|server| …)` (owner pick L2 A: the check is one line in the host);
   binding the default token to `default_server` only (it would miss `--server http://127.0.0.1:…`).

## Decisions: command-exit-code

5. **`cicada_app::Exit(pub u8)`**, a public error type next to `AppError`: `Debug`, `Clone`, `Copy`, `PartialEq`,
   `Eq`, `Display` (`exit code 3`) and `std::error::Error`, so `return Err(Exit(1).into())` or `Err(Exit(1))?` works
   in a host command; the rustdoc says that `anyhow::Error::msg(Exit(1))` or a boxed `Exit` is not found.
   A code of 0 is allowed; 2 is the host's choice, though it means a usage error elsewhere. Built-in commands do not
   make one. Not taken: `std::process::ExitCode` (it cannot be read back or compared in tests); changing the result
   type of the closure (it breaks hosts).
6. **Found at the top only.** Only an `Exit` returned as it is, the outermost error itself
   (`error.chain().next()` downcasts to `Exit`), exits silently with its code. An `Exit` under `.context(…)` or in
   the `source()` chain of a host's error is an ordinary error: `error: …` with every message, exit 1. Reason: an
   outer message is the host's words and must not be swallowed; one rule for both kinds of wrapping. Not taken:
   `anyhow::Error::downcast_ref`, which sees through `.context()` and drops its message; searching the whole chain.
7. **How it travels.** The host command path of `run_with` turns a host command's top-level `Exit` into a
   crate-private marker inside today's `AppError::Failed(error)`; `AppError::exit_code()` gives the marker's code, 1
   for any other `Failed`. `run` and `run_async` print nothing for it and return that code as
   their `ExitCode`; every other error is printed as today (`error: …`). Nothing calls `std::process::exit`, so
   standard output is flushed as today when `main` returns. Not taken: a new variant `AppError::Exit` (the enum is not
   `#[non_exhaustive]`, so a new variant breaks a host's exhaustive `match`: no patch).
8. **Host commands only.** Only the host command path makes the marker. An `Exit` from a start hook, the token
   function of `tokens_with` or the function of `node_config_for` is an ordinary error: `error: exit code 4`, exit 1,
   as their requirements say. An `Exit` from a task is handled as any other task error: `node.rs` wraps it as
   `task <name> ended before the stop: …` (exit 1) before the stop, and only logs it as a warning after the stop. Reason: Factory asked for host commands;
   the three requirements of hooks, tokens and node config stay true, and a node never exits silently. Not taken:
   any host code (design review round 1: it contradicts those requirements and tasks would differ); a new `AppError`
   variant (no patch).

## Decisions: log-empty-rust-log

9. **A blank `RUST_LOG` counts as unset** for the logging of `serve` and `worker` (`logging::run_filter`): empty or
   only spaces, then the host's directives of `App::log_default` when they parse, else `info,sqlx=warn`. This holds
   also without `log_default`, where such a node logs at the default instead of not at all. Reason: tracing-subscriber
   0.3.23 parses `EnvFilter::try_new("")` into a filter with no directives and no default, so nothing logs; `cicada-app`
   treats blank `CICADA_…` variables as unset, and `EnvFilter::from_env_lossy` treats an empty variable as missing.
   This reverses decision 9 of `app-host-command` ("a blank one parses, so it wins"). Blank directives of
   `App::log_default("")` count as none too: the default applies. A node that should log nothing sets
   `RUST_LOG=off`. Not taken: keeping it (a node that logs nothing hides every failure); only with `log_default` (the
   same silence without it).

## Decisions: app-command-aliases

10. **Aliases in the clash check** (`command::check_hosts`). Its reason, that a name means the same in every build,
    covers aliases. It refuses, with exit code 2 and naming the command and the alias or flag:
    - a host command alias of any kind (`alias`, `visible_alias`, hidden or visible, all of `get_all_aliases`) equal to
      a built-in command's name or alias;
    - a host command's subcommand flag (`short_flag`, `long_flag`) or its alias (`get_all_short_flag_aliases`,
      `get_all_long_flag_aliases`) equal to a reserved flag (`--context`, `--server`, `--token`, `-o`/`--output`,
      `-h`/`--help`, `-V`/`--version`);
    - an argument alias, long or short, visible or not (`Arg::get_all_aliases`, `get_all_short_aliases`), equal to a
      reserved flag.

    - a host command's name or alias equal to another host command's name or alias, as two host commands with one
      name are refused today: clap checks it only in debug builds, and a release build would silently pick one.
    - two host commands with the same subcommand flag or flag alias (`short_flag`, `long_flag` and their aliases),
      for the same reason.

    The built-in names come with their aliases from the command tree. Built-in commands have no aliases today (no
    `alias` in `cli.rs` or `settings.rs`), but a later one is covered. Not taken: the type's own subcommands (not
    checked, by design).
11. **Two rustdoc lines.** `node_command` says that it answers false for a host command. `App::command`'s warning
    reads: a built-in command or a global flag that a later version adds breaks a host that uses its name.
12. **A test fix.** `tests/cli.rs`, `nodes_types_and_health`, reads the node list right after `system.start()`; it waits
    for the node row with a poll as `tests/app.rs` does with `eventually`, before it reads it.

## Tests

Four existing requirements of `openspec/specs/app` change and are repeated whole as MODIFIED, one per change: "A host
command reaches the server as the operator commands do", "A host adds a command of its own", "The host sets the default
log filter" and "A host command never shadows a built-in one". `command-exit-code` also adds "A host command chooses its
exit code". Each new scenario gets a test:

- `config.rs` unit test: the default token comes after the flag, the variable and the context's token; a context with
  a server and no token takes it; a context with an `Authorization` header keeps its header; a blank one gives no
  token; `server()` is unchanged; `Debug` shows `***`, not the
  token. In `tests/cli.rs`, a host command with only `default_token` reaches a local listener with
  `Authorization: Bearer <default>`.
- `tests/cli.rs` through `run_with`: `Exit(3)` gives `Err` with `exit_code() == 3` and nothing written to `out`;
  `.context("x")` on it gives 1 and prints `error: x: …`; an error whose source is `Exit(3)` gives 1 and its message;
  `Exit(0)` gives 0; a start hook of `serve` that returns `Exit(4)` gives 1 and `error: exit code 4`. A unit
  test in `lib.rs` of what `run` prints: nothing for an `Exit`, `error: …` otherwise (split the printing from
  `exit_code` into a pure helper).
- `logging.rs`: `the_run_filter_takes_rust_log_else_the_host_s_directives_else_the_default` gets `Some("")` and
  `Some("  ")`, with the host's directives and without, and blank host directives.
- `command.rs`: `host_commands_that_shadow_a_built_in_one_are_refused` gets each alias kind above, an alias of one
  host command equal to another's name, and a check that the built-in list holds the tree's aliases.
  `nodes_types_and_health` waits for the node row.

E2E: `log-empty-rust-log` touches the start of `serve` and `worker`. The sample image sets `RUST_LOG=info,sqlx=warn`, so
E2E behaviour does not change. The last task runs the class `SampleExecutorTest` (`serve` and two `worker`s of `App`).

## Docs

No doctest, link, guarantee row or skill route breaks: the APIs are additive and no heading moves.
`docs/reference/cli.md` stays. Prose that becomes wrong: `docs/guide/app.md`, "Settings", says "A `RUST_LOG` that parses
wins, a blank one too". Each change folder has its own `docs-handoff.md`, together covering:

- app guide, "Commands of the host": `default_token` and its warning, next to `default_server`; `Exit` and the exit
  codes; aliases in the refused names and flags;
- app guide, "Server and credentials": the host's default token as the last source of the token, for host commands only;
- app guide, "Settings", and operations if they mention it: a blank `RUST_LOG` counts as unset.

The builder writes the four lines under `0.32.1` of `CHANGELOG.md` (builder.md, Version): two Added, two Fixed. The
Fixed lines name the two behaviour changes: an empty `RUST_LOG=` no longer silences a node (use `off`), and a host
whose command alias shadows a built-in name or another host command now fails every command line with exit code 2.
