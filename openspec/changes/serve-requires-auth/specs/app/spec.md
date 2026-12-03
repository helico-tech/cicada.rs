## MODIFIED Requirements

### Requirement: Without a tokens file `serve` stays open and host layers keep working

Without tokens `serve` SHALL start only with `App::host_auth()` or `--no-auth` / `CICADA_NO_AUTH=true`, SHALL then
check no token and SHALL log so at start, as a warning with `--no-auth`. The token check SHALL wrap the API before
the functions of `App::http`, so a host's layers run first and routes a host merges are not checked.

#### Scenario: No file

- **WHEN** `serve` runs without tokens and with `--no-auth`
- **THEN** every route answers without a token, and the start log warns that the token check is off

#### Scenario: Beyond loopback without a file

- **WHEN** `serve` listens on `0.0.0.0:8080` without tokens and with `--no-auth`
- **THEN** it logs a warning that the token check is off

#### Scenario: A host layer and a host route

- **WHEN** the host adds a refusing layer and, after it, a route `/info` through `App::http`, with `App::tokens` set
- **THEN** a request to the API gets the host layer's refusal first, and `GET /info` answers without a token

#### Scenario: A nested API

- **WHEN** the host nests the API under `/api` and a worker token calls `POST /api/leases`
- **THEN** the token check lets it through, and `DELETE /api/actors/{type}/{key}` is `403`

### Requirement: `serve` checks scoped bearer tokens from a tokens file

`serve` SHALL take its tokens from `App::tokens`, lines `<scope> sha256:<hex>` (scopes `worker` and `operator`, hex
in either case), SHALL hash each presented bearer token with SHA-256 and compare it with every stored hash in constant
time. A bad line SHALL fail `serve` with exit code 2 before the store opens, naming `App::tokens` and the line but not
its text. `--tokens-file` and `CICADA_TOKENS_FILE` SHALL not exist.

#### Scenario: A good file

- **WHEN** the host gives `App::tokens` one worker and one operator hash and a comment line
- **THEN** `serve` logs that the token check is on with one token of each scope

#### Scenario: Upper-case hex

- **WHEN** a line of `App::tokens` holds its hash in upper-case hex
- **THEN** `serve` starts, and the token whose hash it is gets past the check

#### Scenario: A plain token pasted into the file

- **WHEN** a line of `App::tokens` holds a token without the `sha256:` prefix
- **THEN** `serve` fails with exit code 2, the error names `App::tokens` and the line number, and the token does not
  appear in it

#### Scenario: A missing file

- **WHEN** `serve` gets `--tokens-file` or `CICADA_TOKENS_FILE` is set
- **THEN** the flag is refused as unknown (exit code 2), and the variable is ignored

## ADDED Requirements

### Requirement: `serve` requires auth unless the operator opts out

`serve` SHALL start only with tokens of `App::tokens`, with `App::host_auth()`, or with `--no-auth` /
`CICADA_NO_AUTH=true`. Without any it SHALL fail with exit code 2 before the store opens.

#### Scenario: No auth and no opt-out

- **WHEN** `serve --store a.db` runs with no `App::tokens`, no `App::host_auth()` and no `--no-auth`
- **THEN** it fails with exit code 2, the error names `App::tokens`, `App::host_auth` and `--no-auth`, and `a.db` is not
  created

#### Scenario: The host authenticates

- **WHEN** the host calls `App::host_auth()` and adds a refusing layer, and `serve` runs without tokens
- **THEN** it starts, a request without the host's credential gets the layer's refusal, and the start log says the
  host authenticates

#### Scenario: Conflicting settings

- **WHEN** `serve` gets `--no-auth` with `App::tokens` or `App::host_auth()`, or `CICADA_NO_AUTH=yes`
- **THEN** it fails with exit code 2 and the error names the flag or the variable
