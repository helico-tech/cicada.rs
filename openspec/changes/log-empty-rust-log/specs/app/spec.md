## MODIFIED Requirements

### Requirement: The host sets the default log filter

The logging of `serve` and `worker` in `run` SHALL take `RUST_LOG` when it parses and is not blank; a `RUST_LOG` that is
empty or only spaces SHALL count as unset. When `RUST_LOG` is unset, blank or does not parse,
`App::log_default(directives)` SHALL replace `info,sqlx=warn`, with the cap on `bollard` kept; without it, or when its
directives are blank, the filter SHALL be `info,sqlx=warn`. Directives that do not parse SHALL fail `serve` and `worker`
with exit code 2 before anything starts, also in `run_with` and whatever `RUST_LOG` says, naming `App::log_default`.
Other commands SHALL not check them. The last call SHALL win.

#### Scenario: The host's default

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` is unset
- **THEN** a `debug` event of `myapp` reaches the log, and a `debug` event of `bollard` does not

#### Scenario: RUST_LOG wins

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` is `warn`
- **THEN** an `info` event of `myapp` does not reach the log

#### Scenario: A RUST_LOG that does not parse

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` does not parse
- **THEN** the host's directives filter the log

#### Scenario: A blank RUST_LOG

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` is empty or only spaces
- **THEN** the host's directives filter the log: a `debug` event of `myapp` reaches it

#### Scenario: A blank RUST_LOG without the host's directives

- **WHEN** the host gives no `App::log_default` and `RUST_LOG` is empty
- **THEN** `info,sqlx=warn` filters the log: an `info` event of `cicada` reaches it, and a `debug` event does not

#### Scenario: Blank directives of the host

- **WHEN** the host gives `App::log_default("")` and `RUST_LOG` is unset
- **THEN** `info,sqlx=warn` filters the log

#### Scenario: Bad directives

- **WHEN** the host gives `App::log_default("myapp=loud")`, and the binary runs `serve --store a.db` or
  `worker --store a.db`
- **THEN** it fails with exit code 2, the error names `App::log_default`, and `a.db` is not created

#### Scenario: Other commands

- **WHEN** the host gives directives that do not parse, and the binary runs `get actors`
- **THEN** the command is not refused for them
