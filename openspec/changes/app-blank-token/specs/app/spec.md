## MODIFIED Requirements

### Requirement: A host command reaches the server as the operator commands do

A `CommandContext` SHALL resolve the server, context and token from `--context`, `--server` and `--token`, given
before or after the command, else from `CICADA_SERVER`, `CICADA_CONTEXT` and `CICADA_TOKEN`, else from the config
file, with the context's headers. Its `default_server` SHALL apply only when none of them gives a server. Its
`default_token` SHALL apply only when none of them gives a token, also when a context gives the server; a context
whose headers hold `Authorization` gives a token. It SHALL not change the server. The default token SHALL be
trimmed, and a blank one SHALL count as none; a blank token of a flag, variable or context SHALL count as none too.
`Debug` SHALL show the default token as `***`. `client` SHALL send the token and headers and give up after its
timeout. A host command SHALL refuse `-o`.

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

#### Scenario: The host's default token

- **WHEN** a host command's context has `default_token("local")`, `--server` names a server, no flag, variable or
  context gives a token, and `run` calls the server through `client`
- **THEN** each request carries `Authorization: Bearer local`, and `server()` gives the server of `--server`

#### Scenario: The operator's token wins over the default

- **WHEN** a host command's context has `default_token("local")`, and `--token`, `CICADA_TOKEN` or the chosen context
  gives the token `t1`
- **THEN** each request carries `Authorization: Bearer t1`

#### Scenario: A context with a server and no token

- **WHEN** a host command's context has `default_token("local")`, and the current context of the config file gives a
  server but no token
- **THEN** each request to that server carries `Authorization: Bearer local`

#### Scenario: A context's own Authorization header

- **WHEN** a host command's context has `default_token("local")`, and the current context of the config file gives a
  server, no token, and the header `Authorization: Basic abc`
- **THEN** each request carries `Authorization: Basic abc`

#### Scenario: A blank default token

- **WHEN** a host command's context has `default_token("  ")`, and no flag, variable or context gives a token
- **THEN** the requests carry no `Authorization` header

#### Scenario: A default token with whitespace at its ends

- **WHEN** a host command's context has `default_token("local\n")`, and no flag, variable or context gives a token
- **THEN** each request carries `Authorization: Bearer local`

#### Scenario: A blank context token and the host's default token

- **WHEN** a host command's context has `default_token("local")`, and the current context of the config file gives a
  server and `token = "  "`
- **THEN** each request carries `Authorization: Bearer local`

#### Scenario: The default token stays hidden

- **WHEN** a host command formats its context with `{:?}` after `default_token("s3cret")`
- **THEN** the text shows `***` and not `s3cret`

#### Scenario: No server

- **WHEN** no flag, variable, context or default gives a server
- **THEN** `server()` and `client()` fail with the hint of the spec `cli` on how to name a server

#### Scenario: The output flag

- **WHEN** the binary runs `myapp run task.toml -o json`
- **THEN** it is a usage error with exit code 2 that says `run` does not take `-o`, without "only its log"
