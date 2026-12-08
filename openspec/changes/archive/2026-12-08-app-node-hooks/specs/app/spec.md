## ADDED Requirements

### Requirement: The host adds to the help of serve and worker

`App::node_help(text)` SHALL print `text` after the help of `serve` and of `worker`, after `worker`'s own text. The
last call SHALL win. The top help and the help of the other commands SHALL not show it.

#### Scenario: The help of a node command

- **WHEN** the host calls `App::node_help("Config: MYAPP_CONFIG names the file.")`, and the binary runs
  `serve --help` or `worker -h`
- **THEN** the help ends with that text

#### Scenario: Other help

- **WHEN** the binary runs `--help` or `get --help`
- **THEN** the text is not in the help

### Requirement: Only serve calls the host's token function

`App::tokens_with(f)` SHALL act as `App::tokens` with the lines `f` returns. `serve` SHALL call `f` once, before the
store opens; no other command and no help SHALL call it. `--no-auth` or `CICADA_NO_AUTH=true` SHALL fail `serve`
with exit code 2 without calling `f`. An error of `f` SHALL fail `serve` with exit code 1; a bad line SHALL fail it with exit code 2, naming
`App::tokens_with` and the line.

#### Scenario: Serve asks once

- **WHEN** the host gives `App::tokens_with` a function that returns one worker line, and the binary runs `serve`
- **THEN** the function is called once, and `serve` logs that the token check is on

#### Scenario: Other commands never ask

- **WHEN** the binary runs `worker`, `get actors`, a host command or `serve --help`
- **THEN** the function is not called

#### Scenario: The opt-out

- **WHEN** the binary runs `serve --no-auth`, or `serve` with `CICADA_NO_AUTH=true`
- **THEN** it fails with exit code 2, and the function is not called

#### Scenario: The function fails

- **WHEN** the function returns an error, and the binary runs `serve --store a.db`
- **THEN** `serve` fails with exit code 1 and that error, and `a.db` is not created

#### Scenario: A bad line

- **WHEN** the function returns a line without the `sha256:` prefix
- **THEN** `serve` fails with exit code 2, the error names `App::tokens_with` and the line number, and the line's
  text does not appear in it

### Requirement: The host sets the default log filter

`App::log_default(directives)` SHALL replace `info,sqlx=warn` in `run`'s logging when `RUST_LOG` is unset or does
not parse, with the cap on `bollard` kept; a `RUST_LOG` that parses SHALL win. Directives that do not parse SHALL fail
`serve` and `worker` with exit code 2 before anything starts, also in `run_with` and whatever `RUST_LOG` says, naming
`App::log_default`. Other commands SHALL not check them. The last call SHALL win.

#### Scenario: The host's default

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` is unset
- **THEN** a `debug` event of `myapp` reaches the log, and a `debug` event of `bollard` does not

#### Scenario: RUST_LOG wins

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` is `warn`
- **THEN** an `info` event of `myapp` does not reach the log

#### Scenario: A RUST_LOG that does not parse

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` does not parse
- **THEN** the host's directives filter the log

#### Scenario: Bad directives

- **WHEN** the host gives `App::log_default("myapp=loud")`, and the binary runs `serve --store a.db` or
  `worker --store a.db`
- **THEN** it fails with exit code 2, the error names `App::log_default`, and `a.db` is not created

#### Scenario: Other commands

- **WHEN** the host gives directives that do not parse, and the binary runs `get actors`
- **THEN** the command is not refused for them

## MODIFIED Requirements

### Requirement: `serve` checks scoped bearer tokens from the host

`serve` SHALL take its tokens from `App::tokens` or `App::tokens_with`, lines `<scope> sha256:<hex>` (scopes
`worker` and `operator`, hex in either case), SHALL hash each presented bearer token with SHA-256 and compare it with
every stored hash in constant time. The last call of `App::tokens` or
`App::tokens_with` SHALL win. A bad line, or lines without a token, SHALL fail `serve` with exit code 2 before the
store opens, naming the method and the line but not its text.

#### Scenario: Good tokens

- **WHEN** the host gives `App::tokens` one worker and one operator hash and a comment line
- **THEN** `serve` logs that the token check is on with one token of each scope

#### Scenario: Upper-case hex

- **WHEN** a line of `App::tokens` holds its hash in upper-case hex
- **THEN** `serve` starts, and the token whose hash it is gets past the check

#### Scenario: A plain token pasted into the tokens

- **WHEN** a line of `App::tokens` holds a token without the `sha256:` prefix
- **THEN** `serve` fails with exit code 2, the error names `App::tokens` and the line number, and the token does not
  appear in it

#### Scenario: No token in the lines

- **WHEN** the host gives `App::tokens` only comments and blank lines
- **THEN** `serve` fails with exit code 2, and the error names `App::tokens`

#### Scenario: The last call wins

- **WHEN** the host calls `App::tokens` and then `App::tokens_with`, or the other way round
- **THEN** `serve` checks the tokens of the later call, and calls the function only when it came later

### Requirement: `serve` requires auth unless the operator opts out

`serve` SHALL start only with tokens of `App::tokens` or `App::tokens_with`, with `App::host_auth()`, or with
`--no-auth` / `CICADA_NO_AUTH=true`. Without any it SHALL fail with exit code 2 before the store opens. The opt-out
with `App::tokens`, `App::tokens_with` or `App::host_auth()` SHALL fail it the same way. `worker` SHALL have no
`--no-auth`.

#### Scenario: No auth and no opt-out

- **WHEN** `serve --store a.db` runs with no `App::tokens`, no `App::tokens_with`, no `App::host_auth()` and no
  `--no-auth`
- **THEN** it fails with exit code 2, the error names `App::tokens`, `App::host_auth` and `--no-auth`, and `a.db` is not
  created

#### Scenario: Tokens from the host's function

- **WHEN** the host gives `App::tokens_with` a function that returns one operator line, and `serve` runs without an
  opt-out
- **THEN** it starts, and a request without that token gets `401`

#### Scenario: The host authenticates

- **WHEN** the host calls `App::host_auth()` and adds a refusing layer, and `serve` runs without tokens
- **THEN** it starts, a request without the host's credential gets the layer's refusal, and the start log says the
  host authenticates

#### Scenario: Both checks

- **WHEN** the host calls `App::host_auth()` with a refusing layer and gives `App::tokens`
- **THEN** a request gets the layer's refusal first, and one that passes the layer still needs a token

#### Scenario: Conflicting settings

- **WHEN** `serve` gets `--no-auth` or `CICADA_NO_AUTH=true` with `App::tokens`, `App::tokens_with` or
  `App::host_auth()`, or `CICADA_NO_AUTH=yes`
- **THEN** it fails with exit code 2 before the store opens, and the error names the flag or the variable
