## ADDED Requirements

### Requirement: A host adds a command of its own

`App::command(name, about, run)` SHALL add a command named `name` that parses its arguments with the host's
`clap::Args` type and runs `run` with them and a `CommandContext`. `Ok` SHALL give exit code 0, `Err` exit code 1,
refused arguments exit code 2 without calling `run`. The top help SHALL list it as `name` with `about`, before `help`,
whatever name and about the type's attributes give. `node_command` SHALL not count it; `App::run` and `App::run_async` SHALL set up no logging
for it.

#### Scenario: A host command runs

- **WHEN** a binary with `App::command("run", …)` runs `myapp run task.toml`
- **THEN** `run` gets the parsed arguments, and the command ends with exit code 0 when `run` returns `Ok`

#### Scenario: A host command fails

- **WHEN** `run` returns an error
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

### Requirement: A host command reaches the server as the operator commands do

A `CommandContext` SHALL resolve the server, context and token from `--context`, `--server` and `--token`, given
before or after the command, else from `CICADA_SERVER`, `CICADA_CONTEXT` and `CICADA_TOKEN`, else from the config
file, with the context's headers. Its `default_server` SHALL apply only when none of them gives a server. `client`
SHALL send the token and headers and give up after its timeout. A host command SHALL refuse `-o`.

#### Scenario: The host's default server

- **WHEN** a host command's context has `default_server("http://127.0.0.1:8080")`, and no flag, variable or context
  gives a server
- **THEN** `server()` gives `http://127.0.0.1:8080`

#### Scenario: The operator's server wins over the default

- **WHEN** `--server`, `CICADA_SERVER` or the current context of the config file gives a server
- **THEN** the context resolves to that server, not to the default

#### Scenario: The token

- **WHEN** `CICADA_TOKEN` is `t1` and `run` calls the server through `client`
- **THEN** each request carries `Authorization: Bearer t1`

#### Scenario: No server

- **WHEN** no flag, variable, context or default gives a server
- **THEN** `server()` and `client()` fail with the hint of the spec `cli` on how to name a server

#### Scenario: The output flag

- **WHEN** the binary runs `myapp run task.toml -o json`
- **THEN** it is a usage error with exit code 2 that says `run` does not take `-o`, without "only its log"

### Requirement: A host command never shadows a built-in one

Before it reads any command line, the binary SHALL fail with exit code 2, naming the command, when a host command's
final name is a built-in command's (`serve`, `worker`, an operator command, `tui`, `help`, whatever features and
types), when two host commands share a name, or when the host type's arguments use the id or flag of `--context`,
`--server`, `--token`, `-o`, `-h`/`--help` or `-V`/`--version`. The type's own subcommands SHALL not be checked.

#### Scenario: The name of an operator command

- **WHEN** a host adds a command named `get`, and the binary runs `--help`
- **THEN** it fails with exit code 2, and the error names `get`

#### Scenario: A node command's name in a binary without types

- **WHEN** a binary without types adds a host command named `serve`
- **THEN** every command line fails with exit code 2

#### Scenario: Two commands with one name

- **WHEN** a host adds two commands named `run`
- **THEN** every command line fails with exit code 2, and the error names `run`

#### Scenario: A server flag of the host's own

- **WHEN** the arguments of the host command `run` have a flag `--server`
- **THEN** every command line fails with exit code 2, and the error names `run` and `--server`

#### Scenario: A version flag of the host's own

- **WHEN** the arguments of the host command `run` have a flag `-V`
- **THEN** every command line fails with exit code 2, and the error names `run` and `-V`

## RENAMED Requirements

- FROM: `### Requirement: A binary without types has only the operator commands`
- TO: `### Requirement: A binary without types has only the operator and host commands`

## MODIFIED Requirements

### Requirement: A binary without types has only the operator and host commands

A binary built from an `App` that hosts no type SHALL have neither `serve` nor `worker`: besides the operator
commands it SHALL have only the host's commands of `App::command`. `cicada-app` SHALL build the binary `cicada`, which
is such a binary, with no host command.

#### Scenario: An operator command of the plain binary

- **WHEN** `cicada get actors` is run against a node
- **THEN** it lists the actors of that node, as the spec `cli` says

#### Scenario: No serve without types

- **WHEN** `cicada serve --store actors.db` is run
- **THEN** the command line refuses `serve` as a command it does not know, with exit code 2

#### Scenario: The version of the plain binary

- **WHEN** `cicada --version` is run
- **THEN** it prints `cicada` and the version of the crate

#### Scenario: A host command without types

- **WHEN** an `App` without types adds the host command `run`, and the binary runs `run`
- **THEN** the host's `run` runs, and `serve` is still a command the binary does not know
