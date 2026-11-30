## ADDED Requirements

### Requirement: `serve` checks scoped bearer tokens from a tokens file

With `--tokens-file` or `CICADA_TOKENS_FILE`, `serve` SHALL read lines `<scope> sha256:<hex>` (scopes `worker` and
`operator`, hex in either case), SHALL hash each presented bearer token with SHA-256 and compare it with every stored
hash in constant time. A bad file SHALL fail `serve` with exit code 2 before the store opens, naming the line but not
its text.

#### Scenario: A good file

- **WHEN** `serve` starts with a tokens file of one worker and one operator hash and a comment line
- **THEN** it logs that the token check is on with one token of each scope

#### Scenario: Upper-case hex

- **WHEN** a line of the tokens file holds its hash in upper-case hex
- **THEN** `serve` starts, and the token whose hash it is gets past the check

#### Scenario: A plain token pasted into the file

- **WHEN** a line of the tokens file holds a token without the `sha256:` prefix
- **THEN** `serve` fails with exit code 2, the error names the line number, and the token does not appear in it

#### Scenario: A missing file

- **WHEN** `CICADA_TOKENS_FILE` names a file that does not exist
- **THEN** `serve` fails with exit code 2 before it opens the store, and the error names `CICADA_TOKENS_FILE`

### Requirement: A worker token reaches only what a worker needs

A `worker` token SHALL reach `GET /types`, `GET` and `PUT /types/{name}`, the four `/leases` routes, create, send and
`PUT /watches`, matched by method and matched route template. An `operator` token SHALL reach every route. `GET`
and `HEAD` on `/health` and `/ready` SHALL need no token. Every other route, and a request that matches no route,
SHALL need `operator`.

#### Scenario: A worker leases, creates, sends and watches

- **WHEN** a worker token registers a type, leases, creates an actor, sends to it and sets a watch
- **THEN** none of these requests is refused by the token check

#### Scenario: A worker token on an operator route

- **WHEN** a worker token calls `DELETE /actors/{type}/{key}` or `GET /actors`
- **THEN** the answer is `403` with problem type `urn:cicada:problem:forbidden`, and nothing is deleted

#### Scenario: A worker token on an unknown path

- **WHEN** a worker token calls a path that matches no route
- **THEN** the answer is `403` with problem type `urn:cicada:problem:forbidden`

#### Scenario: The method keeps a worker out under a prefix

- **WHEN** the host nests the API under `/api` and a worker token calls `GET /api/actors/{type}/{key}/messages`
- **THEN** the answer is `403`, although `POST` on that path is a worker route

#### Scenario: An operator token

- **WHEN** an operator token calls any route of the API
- **THEN** the token check lets it through

#### Scenario: Health without a token

- **WHEN** a request without a token asks `GET /health` or `GET /ready`
- **THEN** it gets the health answer

### Requirement: A request without a known token is unauthorized

When the check is on, a request with no or two `Authorization` headers, a scheme other than `Bearer`
(case-insensitive), a token under 32 characters or an unknown token SHALL get `401` with problem type
`urn:cicada:problem:unauthorized` and `WWW-Authenticate: Bearer realm="cicada"`, as problem+json. No `401` or `403`
detail and no log line SHALL hold the header or the token.

#### Scenario: No token

- **WHEN** a request without a token asks `PUT /actors/{type}/{key}`
- **THEN** the answer is `401 unauthorized` with `WWW-Authenticate`, and no actor is created

#### Scenario: An unknown token

- **WHEN** a request carries a bearer token whose hash is not in the file
- **THEN** the answer is `401 unauthorized`, and neither the body nor the log holds the token

#### Scenario: Two Authorization headers

- **WHEN** a request carries two `Authorization` headers, one of them with a known token
- **THEN** the answer is `401 unauthorized`

#### Scenario: The scheme in lower case

- **WHEN** a request carries `Authorization: bearer <known worker token>` on `POST /leases`
- **THEN** the token check lets it through

#### Scenario: A short token

- **WHEN** a request carries a bearer token of 31 characters, even one whose hash is in the file
- **THEN** the answer is `401 unauthorized`

### Requirement: Without a tokens file `serve` stays open and host layers keep working

Without a tokens file `serve` SHALL check no token and SHALL log so at start, as a warning when it listens beyond
loopback. The token check SHALL wrap the API before the functions of `App::http`, so a host's layers run first and
routes a host merges are not checked.

#### Scenario: No file

- **WHEN** `serve` runs without a tokens file
- **THEN** every route answers as without this change, and the start log says the token check is off

#### Scenario: Beyond loopback without a file

- **WHEN** `serve` listens on `0.0.0.0:8080` without a tokens file
- **THEN** it logs a warning that the token check is off

#### Scenario: A host layer and a host route

- **WHEN** the host adds a refusing layer and, after it, a route `/info` through `App::http`, with a tokens file set
- **THEN** a request to the API gets the host layer's refusal first, and `GET /info` answers without a token

#### Scenario: A nested API

- **WHEN** the host nests the API under `/api` and a worker token calls `POST /api/leases`
- **THEN** the token check lets it through, and `DELETE /api/actors/{type}/{key}` is `403`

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
  check of `--tokens-file` and a layer of the host in `App::http`
