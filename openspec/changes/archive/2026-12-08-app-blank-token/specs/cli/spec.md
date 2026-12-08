## MODIFIED Requirements

### Requirement: The CLI finds its server from flags, environment and a config file

The server URL SHALL be `--server`, else `CICADA_SERVER`, else the `server` of the chosen context. The context SHALL
be `--context`, else `CICADA_CONTEXT`, else the config file's `current-context`. A named context that the file does
not have SHALL be an error. A blank `CICADA_SERVER` or `CICADA_CONTEXT` SHALL count as unset; a non-blank one, and
the flags `--server` and `--context`, SHALL be used as given.

#### Scenario: A flag wins over the environment and the file

- **WHEN** the file's current context has server `http://a`, `CICADA_SERVER` is `http://b` and `--server http://c` is
  given
- **THEN** the command talks to `http://c`

#### Scenario: An unknown context

- **WHEN** `--context nope` is given and the file has no context `nope`
- **THEN** the command fails with exit code 1 and a message naming `nope`, and sends no request

#### Scenario: No server anywhere

- **WHEN** no flag, no environment variable and no config file gives a server
- **THEN** the command fails with exit code 1 and says how to set one

#### Scenario: A blank server variable

- **WHEN** `CICADA_SERVER` is `"  "` and the current context gives the server `http://ctx`
- **THEN** the command talks to `http://ctx`

#### Scenario: A blank context variable

- **WHEN** `CICADA_CONTEXT` is `"  "` and the config file's current context is `dev`
- **THEN** the command uses the context `dev`

### Requirement: The CLI sends the configured credentials

The bearer token SHALL be `--token`, else `CICADA_TOKEN`, else the context's `token`, each trimmed; a token that is
blank after trimming SHALL count as none, so that the next source applies. It SHALL be sent as
`Authorization: Bearer <token>`. The context's `headers` SHALL be sent with every request. `config set-context` SHALL
store the token of `--token` trimmed, and no token when it is blank.

#### Scenario: A token from the context

- **WHEN** the current context has `token = "t1"` and no `--token` or `CICADA_TOKEN` is given
- **THEN** every request carries `Authorization: Bearer t1`

#### Scenario: A blank token variable

- **WHEN** `CICADA_TOKEN` is `"  "` and the current context has `token = "t1"`
- **THEN** every request carries `Authorization: Bearer t1`

#### Scenario: A blank token flag

- **WHEN** `--token ""` is given and `CICADA_TOKEN` is `t2`
- **THEN** every request carries `Authorization: Bearer t2`

#### Scenario: A blank token and no other

- **WHEN** `CICADA_TOKEN` is `"  "`, no `--token` is given and the context gives no token and no headers
- **THEN** the requests carry no `Authorization` header

#### Scenario: A token with whitespace at its ends

- **WHEN** `CICADA_TOKEN` is `" ab\n"`
- **THEN** every request carries `Authorization: Bearer ab`

#### Scenario: A blank token stored by set-context

- **WHEN** `config set-context dev --server http://dev --token "  "` runs
- **THEN** the context `dev` in the config file has no token
