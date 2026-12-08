## ADDED Requirements

### Requirement: A host command chooses its exit code

When the error of a host command of `App::command` is a `cicada_app::Exit(code)` returned as it is (the outermost
error, not under `.context()` nor in a `source()` chain), the binary SHALL exit with `code` and print no `error:` line.
Any other error SHALL stay as it is: `error: …` and exit code 1. Only host commands SHALL do so.

#### Scenario: A host command exits with its own code

- **WHEN** a host command prints a failed run to standard output and returns `Err(Exit(3).into())`
- **THEN** the binary exits with code 3, its standard output holds the run, and nothing is printed to standard error

#### Scenario: Through a context

- **WHEN** a host command returns `Exit(3)` wrapped by `.context("the run failed")`
- **THEN** the binary prints `error: the run failed: exit code 3` and exits with code 1

#### Scenario: Deeper in the chain

- **WHEN** a host command returns an error of its own type whose `source()` is `Exit(3)`
- **THEN** the binary prints `error: ` and the error's message ending with `: exit code 3`, and exits with code 1

#### Scenario: Code zero

- **WHEN** a host command returns `Err(Exit(0).into())`
- **THEN** the binary exits with code 0 and prints no `error:` line

#### Scenario: Other host code

- **WHEN** a start hook of `serve`, the token function of `App::tokens_with` or the function of
  `App::node_config_for` returns `Err(Exit(4).into())`
- **THEN** it is an ordinary error, as its own requirement says: the binary prints `error: exit code 4` and exits with
  code 1; an `Exit` from a task of `App::task` is handled as any other error of a task

#### Scenario: Through run_with

- **WHEN** a host calls `run_with` for a host command that returns `Exit(3)`
- **THEN** it gets `Err(AppError::Failed(_))` whose `exit_code()` is 3, and no `error:` line is written to its output

## MODIFIED Requirements

### Requirement: A host adds a command of its own

`App::command(name, about, run)` SHALL add a command named `name` that parses its arguments with the host's
`clap::Args` type and runs `run` with them and a `CommandContext`. `Ok` SHALL give exit code 0, `Err` exit code 1 with
the error printed, unless the error is an `Exit` with a code of its own; refused arguments exit code 2 without calling
`run`. The top help SHALL list it as `name` with `about`, before `help`, whatever name and about the type's attributes
give. `node_command` SHALL not count it; `App::run` and `App::run_async` SHALL set up no logging for it.

#### Scenario: A host command runs

- **WHEN** a binary with `App::command("run", …)` runs `myapp run task.toml`
- **THEN** `run` gets the parsed arguments, and the command ends with exit code 0 when `run` returns `Ok`

#### Scenario: A host command fails

- **WHEN** `run` returns an error that is no `Exit`
- **THEN** the command fails with exit code 1 and prints the error

#### Scenario: Arguments the host's type refuses

- **WHEN** `myapp run` misses an argument the host's type requires
- **THEN** it is a usage error with exit code 2, and `run` is not called

#### Scenario: The help lists it

- **WHEN** the binary runs `--help`
- **THEN** the commands list `run` with its `about`, after the built-in commands and before `help`

#### Scenario: The host's name and about win over the type's

- **WHEN** the host's type has a doc comment of two paragraphs and `#[command(name = "other", about = "theirs")]`,
  and the host adds it as `App::command("run", "ours", …)`
- **THEN** the top help and `run -h` show `run` and `ours`, `run --help` shows the doc comment as its long help, and
  `other` is no command

#### Scenario: Not a node command

- **WHEN** a host asks `node_command` about `myapp run task.toml`
- **THEN** the answer is no
