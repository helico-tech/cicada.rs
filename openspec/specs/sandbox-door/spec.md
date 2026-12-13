# sandbox-door Specification

## Purpose
`cicada-sandbox door` (ADR 0097, part 7) stands between an agent and the LLM: it takes the run token, puts in the real
key, lets through only the endpoints, fields, blocks and sources its lists allow, and passes the answer back as it
streams.

## Requirements

### Requirement: The door serves the LLM behind the run token with the real key

`cicada-sandbox door` SHALL forward only requests that carry the run token, with every credential header replaced by
the real secret from its key file, and SHALL never send the token upstream nor the secret in a response it makes. A
door file without `keyKind` SHALL send the secret as `x-api-key`; one with `keyKind` `oauthToken` SHALL send it as
`Authorization: Bearer`, with no `x-api-key`, and SHALL add `oauth-2025-04-20` to the betas the request sent, once
even when the request named it; it otherwise checks, forwards and counts as with a key. A door file without the LLM
part SHALL NOT name `keyKind`.

#### Scenario: The key is swapped

- **WHEN** a request with the run token as `x-api-key` reaches a door whose file names no `keyKind`
- **THEN** the upstream gets the real key as `x-api-key`, no `Authorization` and no token

#### Scenario: A subscription's token is swapped in

- **WHEN** a request with the run token as `x-api-key` and the beta `prompt-caching-scope-2026-01-05` reaches a door
  whose file names `keyKind` `oauthToken`
- **THEN** the upstream gets `Authorization: Bearer` with the secret, no `x-api-key`, no token, and an
  `anthropic-beta` holding `prompt-caching-scope-2026-01-05` and `oauth-2025-04-20` once

#### Scenario: Another token

- **WHEN** a request carries another token or none
- **THEN** the door answers 401 and sends nothing upstream

#### Scenario: A kind without the LLM part

- **WHEN** a door file without `upstream`, `keyFile`, `budget` and `prices` names `keyKind`
- **THEN** the door refuses the file at start, naming `keyKind`

### Requirement: The door lets through only what the run may use

The door SHALL answer a path other than messages, token counting, `/ready` and its MCP endpoint `/mcp` with 404, and
SHALL refuse, on the two LLM endpoints, a model without a price, a top-level field, a message key (a `system` message
may also hold `output_config` with only a string `effort`), a top-level `output_config` that is not an object or holds a
key other than a string `effort`, a beta, a content block type or a block key outside its lists, a tool of a server type
its config does not allow, a server tool's blocks, an MCP server, a `source` that is not inline and a `file_id` in a
block or its `source`, and SHALL forward the body it checked.

#### Scenario: A server tool

- **WHEN** a request lists a tool of type `web_search_20250305` and the config allows no server tool
- **THEN** the door answers 403 and sends nothing upstream

#### Scenario: A URL source

- **WHEN** a tool result in `messages` holds an image whose `source` has `type` `url`
- **THEN** the door answers 403 and sends nothing upstream

#### Scenario: A thread of another run

- **WHEN** a request has the top-level field `thread`
- **THEN** the door answers 403 naming the field, and sends nothing upstream

#### Scenario: A tool brought in a message

- **WHEN** a user message holds a `tool_addition` block, or the request names a beta the config does not list
- **THEN** the door answers 403 and sends nothing upstream

#### Scenario: A request as Claude Code sends it

- **WHEN** a request has the headers, the listed betas, the fields, a `role: "system"` message holding
  `output_config` `{"effort": "medium"}` and a `tool_result` holding `tool_reference` blocks, as the recordings of the
  pinned Claude Code show
- **THEN** the door forwards it, with `user-agent` and `x-app` kept and the other extra headers dropped

#### Scenario: A server tool's result sent back

- **WHEN** the config lists `web_fetch` and a request holds a `web_fetch_tool_result` whose document has a `file_id`
- **THEN** the door answers 403 and sends nothing upstream

#### Scenario: A file_id in a tool call's input

- **WHEN** a `tool_use` block's `input` holds a field `file_id`
- **THEN** the door forwards the request

#### Scenario: A URL nested in a document

- **WHEN** a `document` whose source has type `content` holds an image whose source has type `url`
- **THEN** the door answers 403 and sends nothing upstream

#### Scenario: A message with another key

- **WHEN** a message holds a key other than `role`, `content` and a `system` message's `output_config`
- **THEN** the door answers 403 naming the key, and sends nothing upstream

#### Scenario: A system message's effort

- **WHEN** a `system` message holds `output_config` `{"effort": "medium"}`, as Claude Code 2.1.346 sends on every
  request, or an empty `output_config`
- **THEN** the door forwards it

#### Scenario: Another output_config on a message

- **WHEN** a message's `output_config` holds a key other than `effort`, an `effort` that is not a string, or is not
  an object, or a `user` or `assistant` message holds `output_config`
- **THEN** the door answers 403 naming `output_config`, and sends nothing upstream

#### Scenario: A compaction edit

- **WHEN** `context_management.edits` holds an edit whose type does not start with `clear_`
- **THEN** the door answers 403 naming the edit's type, and sends nothing upstream

#### Scenario: A block key outside its type's list

- **WHEN** a `text` block holds a key its type does not allow
- **THEN** the door answers 403 naming the key, and sends nothing upstream

#### Scenario: A schema with a field named source

- **WHEN** a tool's `input_schema` has a property `source` of type `object`
- **THEN** the door forwards the request

#### Scenario: A duplicate key

- **WHEN** a body holds `model` twice, a listed model last and another first
- **THEN** the upstream gets one `model`, the one the door checked

#### Scenario: Another endpoint

- **WHEN** a request goes to `/v1/files`
- **THEN** the door answers 404

#### Scenario: A request's effort

- **WHEN** a request's top-level `output_config` is `{"effort": "high"}`, or empty
- **THEN** the door forwards it

#### Scenario: Another top-level output_config

- **WHEN** a request's top-level `output_config` holds `format` or `task_budget`, an `effort` that is not a string, or
  is not an object
- **THEN** the door answers 403 naming `output_config`, and sends nothing upstream

### Requirement: The door passes the answer through

The door SHALL pass an answer through as it streams, and SHALL answer 502 with an `api_error` body when the upstream
cannot be reached or fails before its answer's headers.

#### Scenario: A streamed response

- **WHEN** the upstream streams a message in ten pieces
- **THEN** the client gets the pieces as they come

#### Scenario: A JSON answer

- **WHEN** the upstream answers a request without `stream` with JSON and the headers `content-type`, `request-id`
  and another
- **THEN** the client gets the body with `content-type` and `request-id`, and without the other header

#### Scenario: An upstream that cannot be reached

- **WHEN** the upstream refuses the connection
- **THEN** the client gets 502 with an `api_error` body

### Requirement: The door starts and stops cleanly

The door SHALL answer `GET /ready` only once it listens with its config read, and its key when the config has the
LLM part, SHALL exit 2 before listening on
bad input, and SHALL stop on SIGTERM after the requests under way.

#### Scenario: Ready

- **WHEN** the door has read its config, and its key when the config has the LLM part
- **THEN** `GET /ready` answers 204 without a token

#### Scenario: A bad config

- **WHEN** `door.json` has an unknown field, only part of `upstream`, `keyFile`, `budget` and `prices`, `betas` or
  `serverTools` without them, no model in `prices`, a price without `contextTokens`, or an empty token
- **THEN** the door exits 2 with the cause on stderr and never listens

#### Scenario: SIGTERM

- **WHEN** the door gets SIGTERM with one response under way
- **THEN** it stops accepting, waits up to 5 seconds and exits 0

### Requirement: The door counts every answer it sent for

The door SHALL count each upstream answer's usage and cost to its end, whether or not its client stays, and SHALL
count an answer cut after the request went out at its `max_tokens` of output, except an SSE `error` before
`message_start`.

#### Scenario: A streamed response

- **WHEN** the upstream streams a message in ten pieces with 100 input and 50 output tokens
- **THEN** the usage file counts 100 input and 50 output tokens

#### Scenario: A client that goes away

- **WHEN** the client drops a stream before its last `message_delta`
- **THEN** the door reads the upstream to its end and the usage file counts its real usage

#### Scenario: A client that hangs up before the headers

- **WHEN** a client sends a request without `stream` and hangs up before the answer's headers
- **THEN** the door still reads and counts the answer, and holds the request's place until then

#### Scenario: A cut stream

- **WHEN** the upstream sends `message_start` with 1,000 input tokens, then an SSE `error` event or ends without
  `message_stop`
- **THEN** the usage file counts 1,000 input tokens and the request's `max_tokens` as output

#### Scenario: A connection reset after the request went out

- **WHEN** the upstream resets the connection after the door sent a request without `stream`, before any answer
- **THEN** the client gets 502, and the usage file counts the model's `contextTokens` as 1-hour cache-write tokens
  and the request's `max_tokens` as output

#### Scenario: Failures that cost nothing

- **WHEN** the upstream refuses the connection, answers 529, or sends an SSE `error` before `message_start`
- **THEN** the usage file counts no cost for that request

### Requirement: The door keeps to the budget

The door SHALL take at most 8 requests at once, SHALL refuse a message request that takes its place once the cost
reaches the budget, and SHALL not cut an answer under way for the budget.

#### Scenario: The budget is spent

- **WHEN** a response brings the cost to the budget
- **THEN** the next request answers 403 without reaching the upstream, and the usage file says `budgetExceeded`

#### Scenario: No max_tokens

- **WHEN** a request to `/v1/messages` has no `max_tokens`, or one that is not a positive integer
- **THEN** the door answers 403 naming the rule, and sends nothing upstream

#### Scenario: A client that hangs up while it waits

- **WHEN** 8 requests are under way and the client of a 9th hangs up while it waits for a place
- **THEN** the 9th is never sent upstream

#### Scenario: Token counting after the budget

- **WHEN** the budget is spent and a request goes to `/v1/messages/count_tokens`
- **THEN** the door forwards it

#### Scenario: A request that waited for a place

- **WHEN** 8 requests are under way, a 9th waits for a place, and the budget is spent before it gets one
- **THEN** the 9th answers 403 without reaching the upstream

#### Scenario: A response under way at the budget

- **WHEN** a response under way would bring the cost past the budget
- **THEN** it ends whole, the cost passes the budget by its output, the next request answers 403, and only then
  does the usage file say `budgetExceeded`

### Requirement: The door writes its usage

The door SHALL write `/out/usage.json` before it is ready, after each counted answer and refusal, and at SIGTERM,
and SHALL start no request after SIGTERM.

#### Scenario: An output folder that cannot be written

- **WHEN** `/out` cannot be written
- **THEN** the door exits 2 before `GET /ready` answers

#### Scenario: SIGTERM

- **WHEN** the door gets SIGTERM with one response under way
- **THEN** it stops accepting, waits up to 5 seconds, writes the usage file and exits 0

#### Scenario: A later write that fails

- **WHEN** a write of the usage file fails after the door is ready
- **THEN** the door logs it on stderr, goes on serving, and the next write puts the whole usage in the file

#### Scenario: A request that waits at SIGTERM

- **WHEN** a request waits for a place when the door gets SIGTERM
- **THEN** it answers 503 and is never sent upstream

#### Scenario: SIGTERM with an answer that does not end

- **WHEN** an answer is still under way 5 seconds after SIGTERM
- **THEN** the usage file counts it as a cut, and the door exits 0

#### Scenario: A final write that fails

- **WHEN** the usage file cannot be written at SIGTERM
- **THEN** the door exits 1

#### Scenario: A bad budget

- **WHEN** `door.json` has the other LLM fields and no `budget`, or a `budget` of 0 or below
- **THEN** the door exits 2 with the cause on stderr and never listens

### Requirement: The door listens on a name

`cicada-sandbox door --listen` SHALL take a host name as well as an address, resolve it once at start and bind every
address it gives, and SHALL exit 2 before it is ready when the name does not resolve or an address cannot be bound.

#### Scenario: A name of its own

- **WHEN** the door starts with `--listen door:8080` and `door` resolves to one of its addresses
- **THEN** it listens on that address only, not on its other networks

#### Scenario: A name it cannot use

- **WHEN** the name does not resolve, or resolves to an address the container does not have
- **THEN** the door exits 2 with the cause on stderr, before `GET /ready` answers

### Requirement: The door's egress proxy

The door SHALL serve an HTTP `CONNECT` proxy behind the run token for the hosts its config lists, by name and port,
SHALL resolve each name itself and connect only to the addresses it checked, SHALL allow only global addresses, and
private ones where the host's entry allows them, and SHALL refuse plain HTTP, counting each refusal by its rule and the
tunnels it opened.

#### Scenario: A listed host

- **WHEN** the agent asks `CONNECT registry.example.com:443` with the run token and the config lists that host
- **THEN** the door answers `200` and relays the connection both ways without reading it

#### Scenario: An unlisted host

- **WHEN** the agent asks a name or a port the config does not list, or an IP address
- **THEN** the door answers `403` with the rule `egressHost`, and counts the name among the refused hosts

#### Scenario: A private address

- **WHEN** a listed name resolves only to a private address and its entry does not allow private addresses
- **THEN** the door answers `403` with the rule `egressPrivate` and opens no connection

#### Scenario: Plain HTTP

- **WHEN** the agent sends a request in absolute form, such as `GET http://example.com/`
- **THEN** the door answers `403` with the rule `egressPlainHttp`

#### Scenario: A wrong token

- **WHEN** the agent asks `CONNECT` with a `Proxy-Authorization` whose password is not the run token
- **THEN** the door answers `407` with the rule `egressToken`; without the header it answers `407` and counts nothing

#### Scenario: Too many tunnels

- **WHEN** the agent asks a 65th tunnel while 64 are open
- **THEN** the door answers `503` with the rule `egressBusy`

#### Scenario: A name that does not resolve or answer

- **WHEN** a listed name does not resolve, or none of its first 3 allowed addresses answers, each within 10 seconds
- **THEN** the door answers `502` or `504`, and counts no refusal

#### Scenario: A bad entry

- **WHEN** the door's config has an `egress` entry with a bad name or port, or `private` on a `*.` entry
- **THEN** the door exits 2 before it is ready

#### Scenario: The egress usage

- **WHEN** the agent opened tunnels and was refused for some names
- **THEN** the door's `usage.json` holds the tunnels opened and the count per refused name, at most 32 names, each a
  valid name or an IP address

### Requirement: The door's MCP endpoint

The door SHALL serve MCP over HTTP at `/mcp` behind the run token, SHALL list only the run's tools of the servers its
config names, each as `<server>__<tool>` with the server's own definition, and SHALL send a call of one of them to its
server with the server's credential, answering the server's result; it SHALL refuse a tool outside the run's list,
SHALL bound each answer in size and time, and SHALL follow no redirect.

#### Scenario: The run's tools

- **WHEN** the agent asks `tools/list` and the config lets the run call `github/create_issue`
- **THEN** the door answers `github__create_issue` with GitHub's own description and input schema, and no other
  GitHub tool

#### Scenario: A call

- **WHEN** the agent calls `github__create_issue`
- **THEN** the door calls `create_issue` on GitHub's server with its credential and answers that server's result

#### Scenario: A tool outside the list

- **WHEN** the agent calls a tool the run may not call
- **THEN** the door answers JSON-RPC error `-32602` and counts the rule `mcpTool`

#### Scenario: No token

- **WHEN** a request to `/mcp` has no run token
- **THEN** the door answers `401` and counts the rule `mcpToken`

#### Scenario: A slow server

- **WHEN** a server does not answer a call within 120 seconds
- **THEN** the door answers the call as a tool error naming the time-out

#### Scenario: A server that fails its list

- **WHEN** one of two servers does not answer `tools/list` within 30 seconds
- **THEN** the door lists the other server's tools of the run, and asks the failed server again at the next
  `tools/list`

#### Scenario: A session the server forgot

- **WHEN** a server answers `404` to the door's session during a call
- **THEN** the door opens a new session and sends the call again, once

#### Scenario: A redirect or a large answer

- **WHEN** a server answers a call with a redirect, or with more than 4 MiB
- **THEN** the door follows no redirect and answers the call as a tool error naming the cause

#### Scenario: A bad entry

- **WHEN** the door's config has an `mcp` server named with `_`, named twice, without tools, or with a bad URL
- **THEN** the door exits 2 before it is ready

#### Scenario: An unreachable server

- **WHEN** a server's name does not resolve, or its connection fails, during a call
- **THEN** the door answers the call as a tool error naming the cause, and counts it among that tool's errors

#### Scenario: A server without a credential

- **WHEN** the config names a server without a credential file
- **THEN** the door calls it with no `Authorization` header

### Requirement: The app's server may be plain HTTP

The door SHALL accept plain HTTP to any host for the MCP server named `app`, the app's own node, and SHALL keep the
upstream's rule, `https` or `http` to a loopback address, for every other server.

#### Scenario: The app over HTTP

- **WHEN** the door's config names the server `app` at `http://node:8080/agent-runs/agent-run/r1/mcp`
- **THEN** the door starts

#### Scenario: Another server over HTTP

- **WHEN** the door's config names the server `github` at `http://example.com/mcp`
- **THEN** the door exits 2 before it is ready

### Requirement: A door without the LLM

A door whose file has no LLM part SHALL serve `/ready` and its proxy, SHALL answer the LLM endpoints with 404, SHALL
read no key and SHALL write a usage with no request and cost 0; a file with only part of the LLM fields SHALL refuse to
start, naming the missing field.

#### Scenario: Only the proxy

- **WHEN** a door's file has hosts and no `upstream`, `keyFile`, `budget` or `prices`
- **THEN** it tunnels to an allowed host, answers `POST /v1/messages` with 404, and its `usage.json` counts the tunnel
  and no request

#### Scenario: Part of the LLM

- **WHEN** a door's file has `upstream` and no `keyFile`
- **THEN** the door does not start, naming `keyFile`

### Requirement: A model's prices can step up past a prompt size

A model's price in the door's file MAY name `above`: a prompt size in tokens and the token prices past it. The door
SHALL count each answer at the step's prices when the answer's prompt (its input, cache-write and cache-read tokens
together) is above that size, and at the model's own prices otherwise; a server tool's request price and the context
window stay the model's own.

#### Scenario: A prompt within the size

- **WHEN** a model's price names `above` with `tokens` 100000, and an answer counts 90,000 input and 5,000 cache-read
  tokens
- **THEN** the door counts it at the model's own prices

#### Scenario: A prompt past the size

- **WHEN** the same model's answer counts 2,000 input, 60,000 cache-write and 50,000 cache-read tokens
- **THEN** the door counts all its tokens at the step's prices

#### Scenario: A cut answer that saw no input

- **WHEN** an answer of a model whose context window is above the step's size is cut before any usage came
- **THEN** the door counts its context window as 1-hour cache-write tokens at the step's prices

#### Scenario: No step

- **WHEN** a model's price names no `above`
- **THEN** the door counts every answer at the model's own prices, as before

### Requirement: The door refuses a step that is no step

The door SHALL refuse at start a step whose `tokens` is 0 or not below the model's `contextTokens`, whose price of a
kind is lower than the model's own, or whose price has more than 6 decimal places.

#### Scenario: A bad step

- **WHEN** a model's `above` has `tokens` 0, or an `input` lower than the model's own
- **THEN** the door exits 2 with the cause on stderr and never listens

### Requirement: A door without the LLM is ready

A door whose file has no LLM part SHALL answer `GET /ready` once it listens, as a door with it does.

#### Scenario: Ready without the LLM

- **WHEN** a door starts from a `door.json` with only `format`, `token` and `egress`
- **THEN** `GET /ready` answers 204 once it listens, and it read no key file
