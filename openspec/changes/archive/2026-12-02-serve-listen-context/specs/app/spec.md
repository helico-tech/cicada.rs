## ADDED Requirements

### Requirement: The host sees where `serve` listens

`App::http_with` SHALL work as `App::http` and SHALL also give each function an `HttpContext` with the address
`serve` is bound to and whether `serve` checks tokens from a tokens file. Functions of `App::http` and
`App::http_with` SHALL apply in the order of the calls.

#### Scenario: Port 0

- **WHEN** `serve` starts with `--listen 127.0.0.1:0` and a function of `App::http_with` records its context
- **THEN** the recorded `listen` equals the address in `Listening on http://…`, and its port is not 0

#### Scenario: The token check

- **WHEN** `serve` starts without a tokens file, and again with one
- **THEN** the context's `token_check` is false the first time and true the second

#### Scenario: Both methods

- **WHEN** the host calls `App::http` with a route `/a` and then `App::http_with` with a refusing layer
- **THEN** `GET /a` gets the layer's refusal, as the layer wraps what came before it
