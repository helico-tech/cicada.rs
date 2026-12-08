## MODIFIED Requirements

### Requirement: A host command never shadows a built-in one

Before it reads any command line, the binary SHALL fail with exit code 2, naming the command, when a host command's
final name or one of its aliases, visible or hidden, is a built-in command's name or alias (`serve`, `worker`, an
operator command, `tui`, `help`, whatever features and types), when two host commands share a name or one's name or
alias is another's name or alias, when two host commands share a short or long subcommand flag or flag alias, when the
host command's own short or long flag or one of their aliases is one of the reserved flags, or when the host type's arguments use the id, flag or alias, long or short, visible or hidden, of
`--context`, `--server`, `--token`, `-o`, `-h`/`--help` or `-V`/`--version`. The type's own subcommands SHALL not be
checked.

#### Scenario: The name of an operator command

- **WHEN** a host adds a command named `get`, and the binary runs `--help`
- **THEN** it fails with exit code 2, and the error names `get`

#### Scenario: A node command's name in a binary without types

- **WHEN** a binary without types adds a host command named `serve`
- **THEN** every command line fails with exit code 2

#### Scenario: Two commands with one name

- **WHEN** a host adds two commands named `run`
- **THEN** every command line fails with exit code 2, and the error names `run`

#### Scenario: An alias with a built-in name

- **WHEN** the host command `run` has the alias `get`, or the visible alias `serve`
- **THEN** every command line fails with exit code 2, and the error names `run` and the alias

#### Scenario: A command flag that is a reserved flag

- **WHEN** the host command `run` has the long flag `server`, or the short flag `V`
- **THEN** every command line fails with exit code 2, and the error names `run` and the flag

#### Scenario: A server flag of the host's own

- **WHEN** the arguments of the host command `run` have a flag `--server`
- **THEN** every command line fails with exit code 2, and the error names `run` and `--server`

#### Scenario: An argument alias that is a reserved flag

- **WHEN** an argument of the host command `run` has the alias `server`, or the short alias `V`
- **THEN** every command line fails with exit code 2, and the error names `run` and `--server` or `-V`

#### Scenario: A version flag of the host's own

- **WHEN** the arguments of the host command `run` have a flag `-V`
- **THEN** every command line fails with exit code 2, and the error names `run` and `-V`

#### Scenario: An alias of one host command is another's name

- **WHEN** the host commands `run` and `go` exist and `go` has the alias `run`
- **THEN** every command line fails with exit code 2, and the error names `go` and the alias

#### Scenario: Two host commands with one subcommand flag

- **WHEN** the host commands `run` and `go` exist, `run` has the long flag `start`, and `go` has the long flag alias
  `start`
- **THEN** every command line fails with exit code 2, and the error names `run`, `go` and `--start`
