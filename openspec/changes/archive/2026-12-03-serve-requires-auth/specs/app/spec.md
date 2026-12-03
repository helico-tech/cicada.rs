## REMOVED Requirements

### Requirement: Without a tokens file `serve` stays open and host layers keep working

**Reason**: `serve` is no longer open by default (ADR 0090); its title and scenarios ("No file", "Beyond loopback
without a file") would become false. OpenSpec refuses renamed scenarios under MODIFIED.
**Migration**: replaced by the ADDED requirement "Without tokens `serve` checks none and host layers keep working".

### Requirement: `serve` checks scoped bearer tokens from a tokens file

**Reason**: the tokens file is removed (ADR 0090); the tokens come from `App::tokens`, and the scenarios named after
the file ("A good file", "A plain token pasted into the file", "A missing file") would become false.
**Migration**: replaced by the ADDED requirement "`serve` checks scoped bearer tokens from the host".

## ADDED Requirements

### Requirement: Without tokens `serve` checks none and host layers keep working

Without tokens `serve` SHALL start only with `App::host_auth()` or `--no-auth` / `CICADA_NO_AUTH=true`, SHALL then
check no token and SHALL log so at start, as a warning with `--no-auth`. The token check SHALL wrap the API before
the functions of `App::http`, so a host's layers run first and routes a host merges are not checked.

#### Scenario: No auth by choice

- **WHEN** `serve` runs without tokens and with `--no-auth`
- **THEN** every route answers without a token, and the start log warns that the token check is off

#### Scenario: Beyond loopback without auth

- **WHEN** `serve` listens on `0.0.0.0:8080` without tokens and with `CICADA_NO_AUTH=true`
- **THEN** it logs a warning that the token check is off

#### Scenario: A host layer and a host route

- **WHEN** the host adds a refusing layer and, after it, a route `/info` through `App::http`, with `App::tokens` set
- **THEN** a request to the API gets the host layer's refusal first, and `GET /info` answers without a token

#### Scenario: A nested API

- **WHEN** the host nests the API under `/api` and a worker token calls `POST /api/leases`
- **THEN** the token check lets it through, and `DELETE /api/actors/{type}/{key}` is `403`

### Requirement: `serve` checks scoped bearer tokens from the host

`serve` SHALL take its tokens from `App::tokens`, lines `<scope> sha256:<hex>` (scopes `worker` and `operator`, hex
in either case), SHALL hash each presented bearer token with SHA-256 and compare it with every stored hash in constant
time. The last call of `App::tokens` SHALL win. A bad line, or lines without a token, SHALL fail `serve` with exit
code 2 before the store opens, naming `App::tokens` and the line but not its text.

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

### Requirement: `serve` has no tokens file

`serve` SHALL have no `--tokens-file`, and a non-blank `CICADA_TOKENS_FILE` SHALL fail `serve` with exit code 2
before the store opens, with an error that names `App::tokens`, so that no deployment loses its token check without a
word.

#### Scenario: A left-over tokens file

- **WHEN** `serve` gets `--tokens-file`, or `CICADA_TOKENS_FILE` is set and not blank
- **THEN** the flag is refused as unknown (exit code 2), and the variable fails `serve` with exit code 2 before the
  store opens and an error that names `App::tokens`

### Requirement: `serve` requires auth unless the operator opts out

`serve` SHALL start only with tokens of `App::tokens`, with `App::host_auth()`, or with `--no-auth` /
`CICADA_NO_AUTH=true`. Without any it SHALL fail with exit code 2 before the store opens. The opt-out with
`App::tokens` or `App::host_auth()` SHALL fail it the same way. `worker` SHALL have no `--no-auth`.

#### Scenario: No auth and no opt-out

- **WHEN** `serve --store a.db` runs with no `App::tokens`, no `App::host_auth()` and no `--no-auth`
- **THEN** it fails with exit code 2, the error names `App::tokens`, `App::host_auth` and `--no-auth`, and `a.db` is not
  created

#### Scenario: The host authenticates

- **WHEN** the host calls `App::host_auth()` and adds a refusing layer, and `serve` runs without tokens
- **THEN** it starts, a request without the host's credential gets the layer's refusal, and the start log says the
  host authenticates

#### Scenario: Both checks

- **WHEN** the host calls `App::host_auth()` with a refusing layer and gives `App::tokens`
- **THEN** a request gets the layer's refusal first, and one that passes the layer still needs a token

#### Scenario: Conflicting settings

- **WHEN** `serve` gets `--no-auth` or `CICADA_NO_AUTH=true` with `App::tokens` or `App::host_auth()`, or
  `CICADA_NO_AUTH=yes`
- **THEN** it fails with exit code 2 before the store opens, and the error names the flag or the variable

## MODIFIED Requirements

### Requirement: The operator commands of the binary go over HTTP

A binary built from `App` SHALL have the operator commands of `cicada`, with the same rules for the server and the
token. They SHALL talk to a server over HTTP, also in a binary that can serve. The help and the hints SHALL name
the binary as it was called. `serve` SHALL refuse `--context`, `--server`, `--token` and `-o`. Worker SHALL accept
HTTP target/auth flags before or after the subcommand and SHALL refuse `-o`/`--output`; its store mode SHALL also
refuse an explicit `--token`. Existing operator behavior SHALL remain unchanged.

#### Scenario: A command of the host's binary

- **WHEN** a host's binary runs `get actors --server` with the address of a serving node
- **THEN** it lists the actors of that node

#### Scenario: No server

- **WHEN** it runs `get actors` with no server from a flag, a variable or a context
- **THEN** the command fails with exit code 1 and the hint of the spec `cli` on how to name a server

#### Scenario: The name in a hint

- **WHEN** a binary called `myapp` runs `get actors` with no server configured
- **THEN** the hint names `myapp config set-context`, not `cicada`

#### Scenario: The version

- **WHEN** the host gave `App::version("myapp 1.2.3")` and the binary runs `--version`
- **THEN** it prints `myapp 1.2.3`; without that call it prints `cicada-app` and the version of the crate

#### Scenario: An operator flag on `serve`

- **WHEN** the binary runs `serve --token secret`
- **THEN** the command fails before anything starts, and the error names the two ways to protect `serve`: the token
  check of `App::tokens` and a layer of the host in `App::http`

### Requirement: The host sees where `serve` listens

`App::http_with` SHALL work as `App::http` and SHALL also give each function an `HttpContext` with the address
`serve` is bound to and whether `serve` checks the tokens of `App::tokens`. Functions of `App::http` and
`App::http_with` SHALL apply in the order of the calls.

#### Scenario: Port 0

- **WHEN** `serve` starts with `--listen 127.0.0.1:0` and a function of `App::http_with` records its context
- **THEN** the recorded `listen` equals the address in `Listening on http://…`, and its port is not 0

#### Scenario: The token check

- **WHEN** `serve` starts with `--no-auth`, and again with `App::tokens`
- **THEN** the context's `token_check` is false the first time and true the second

#### Scenario: Both methods

- **WHEN** the host calls `App::http` with a route `/a` and then `App::http_with` with a refusing layer
- **THEN** `GET /a` gets the layer's refusal, as the layer wraps what came before it

### Requirement: A request without a known token is unauthorized

When the check is on, a request with no or two `Authorization` headers, a scheme other than `Bearer`
(case-insensitive), a token under 32 characters or an unknown token SHALL get `401` with problem type
`urn:cicada:problem:unauthorized` and `WWW-Authenticate: Bearer realm="cicada"`, as problem+json. No `401` or `403`
detail and no log line SHALL hold the header or the token.

#### Scenario: No token

- **WHEN** a request without a token asks `PUT /actors/{type}/{key}`
- **THEN** the answer is `401 unauthorized` with `WWW-Authenticate`, and no actor is created

#### Scenario: An unknown token

- **WHEN** a request carries a bearer token whose hash is not among the tokens of `App::tokens`
- **THEN** the answer is `401 unauthorized`, and neither the body nor the log holds the token

#### Scenario: Two Authorization headers

- **WHEN** a request carries two `Authorization` headers, one of them with a known token
- **THEN** the answer is `401 unauthorized`

#### Scenario: The scheme in lower case

- **WHEN** a request carries `Authorization: bearer <known worker token>` on `POST /leases`
- **THEN** the token check lets it through

#### Scenario: A short token

- **WHEN** a request carries a bearer token of 31 characters, even one whose hash is among the tokens
- **THEN** the answer is `401 unauthorized`
