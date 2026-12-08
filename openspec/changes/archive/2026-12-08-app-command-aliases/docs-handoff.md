# Docs handoff for app-command-aliases

Built with `command-default-token` (ADR 0083: its design and tasks cover this change).

Version: 0.32.1, with the other changes of that batch. Refresh the dependency pins of `docs/how-to/install.md` once it
is published.

## What changed

- The check of host commands (before any command line is read, help and version included) now also refuses, with exit
  code 2 and naming the command and the alias or flag:
  - a host command alias, hidden or visible (`#[command(alias = "get")]`, `visible_alias`), equal to a built-in
    command's name or alias;
  - a host command's name or alias equal to another host command's name or alias (as two host commands with one name
    already were);
  - two host commands with the same subcommand flag or flag alias (`short_flag`, `long_flag` and their aliases);
  - the host command's own `short_flag` or `long_flag`, or one of their aliases, equal to a reserved flag;
  - an argument alias, long or short, hidden or visible (`alias`, `short_alias`, `visible_alias`,
    `visible_short_alias`), equal to a reserved flag (`--context`, `--server`, `--token`, `-o`/`--output`,
    `-h`/`--help`, `-V`/`--version`).
- The built-in names come with the aliases of the command tree (built-in commands have none today).
- Rustdoc: `node_command` says it answers false for a host command; `App::command` says a built-in command or a global
  flag that a later version adds breaks a host that uses its name.
- A test fix: `nodes_types_and_health` in `crates/cicada-app/tests/cli.rs` waits for the node row before it reads it.

Proof: `host_commands_that_shadow_a_built_in_one_are_refused` and `the_built_in_names_hold_the_aliases_of_the_tree` in
`crates/cicada-app/src/command.rs`; the alias case of
`a_host_command_that_shadows_a_built_in_one_fails_every_command_line` in `crates/cicada-app/tests/cli.rs`.

## 1. Aliases in the refused names and flags

**Where.** `docs/guide/app.md`, `Commands of the host`, the bullet **Refused names and flags.**

**Text.** Extend the list: a host command whose name or alias (hidden or visible) is a built-in command's name or alias,
a name, alias or command flag (or flag alias) that another host command has, a command flag of its own (`short_flag`,
`long_flag` or one of their aliases) that is a reserved flag, and arguments whose id, long or short flag, or alias (long
or short, hidden or visible) is `--context`, `--server`, `--token`, `-o`/`--output`, `-h`/`--help` or `-V`/`--version`.
The error names the command and the alias or flag.

**Caveats.** From 0.32.1 a host whose command alias shadows a built-in name or another host command, or whose flag or
argument alias is a reserved flag, fails every command line with exit code 2: such a host renames the alias. The
bullet **Later versions.** already says "built-in command or global flag"; it stays.

## Blocking

None.

## Status

Ran `cargo test -p cicada-app --all-features`, `cargo test -p cicada-examples --test docs`, `--doc` and `--test skill`
(see the batch report). The texts above are proposed; no prose is written.
