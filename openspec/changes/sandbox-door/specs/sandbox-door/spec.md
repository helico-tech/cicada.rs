## ADDED Requirements

### Requirement: The door serves the LLM behind the run token with the real key

`cicada-sandbox door` SHALL forward only requests that carry the run token, with every credential header replaced by
the real key from its key file, and SHALL never send the token upstream nor the key in a response it makes.

#### Scenario: The key is swapped

- **WHEN** a request with the run token as `x-api-key` reaches the door
- **THEN** the upstream gets the real key as `x-api-key` and no token

#### Scenario: Another token

- **WHEN** a request carries another token or none
- **THEN** the door answers 401 and sends nothing upstream

### Requirement: The door lets through only what the run may use

The door SHALL refuse, on both endpoints, a path other than messages and token counting, a model without a price, a
top-level field, a message key, a beta or a content block type outside its lists, a tool of a server type its config does not allow,
a server tool's blocks, an MCP server, a `source` that is not inline and a `file_id` in a block or its `source`, and
SHALL forward the body it checked.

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

- **WHEN** a request has the headers, the listed betas, the fields, a `role: "system"` message and a `tool_result`
  holding `tool_reference` blocks, as the recording of the pinned Claude Code shows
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

- **WHEN** a message holds a key other than `role` and `content`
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

### Requirement: The door streams, counts and keeps to the budget

The door SHALL pass a response through as it streams, count its usage and cost, refuse a request once the cost of
the finished responses and the input of those under way reach the budget, never cut a response under way, and write
its usage to `/out/usage.json`.

#### Scenario: A streamed response

- **WHEN** the upstream streams a message in ten pieces with 100 input and 50 output tokens
- **THEN** the client gets the pieces as they come, and the usage file counts 100 input and 50 output tokens

#### Scenario: A client that goes away

- **WHEN** the client drops a stream before its last `message_delta`
- **THEN** the door reads the upstream to its end and the usage file counts its real usage

#### Scenario: The budget is spent

- **WHEN** a response brings the cost to the budget
- **THEN** the next request answers 403 without reaching the upstream, and the usage file says `budgetExceeded`

#### Scenario: A cut stream

- **WHEN** the upstream sends `message_start` with 1,000 input tokens, then an SSE `error` event or ends without
  `message_stop`
- **THEN** the usage file counts 1,000 input tokens and the request's `max_tokens` as output

#### Scenario: A connection reset after the request went out

- **WHEN** the upstream resets the connection after the door sent a request without `stream`, before any answer
- **THEN** the client gets 502, and the usage file counts the model's `contextTokens` as input and the request's
  `max_tokens` as output

#### Scenario: An upstream that cannot be reached

- **WHEN** the upstream refuses the connection
- **THEN** the client gets 502 with an `api_error` body, and the usage file counts no cost

#### Scenario: A request that waited for a place

- **WHEN** 8 requests are under way, a 9th waits for a place, and the budget is spent before it gets one
- **THEN** the 9th answers 403 without reaching the upstream

#### Scenario: A response under way at the budget

- **WHEN** a response under way would bring the cost past the budget
- **THEN** it ends whole, the cost passes the budget by its output, the next request answers 403, and only then
  does the usage file say `budgetExceeded`

### Requirement: The door starts and stops cleanly

The door SHALL answer `GET /ready` only once its config, key and `/out` are usable, SHALL exit 2 before listening on bad
input, and SHALL write its usage file and exit 0 on SIGTERM.

#### Scenario: Ready

- **WHEN** the door has read its config and key
- **THEN** `GET /ready` answers 204 without a token

#### Scenario: A bad config

- **WHEN** `door.json` has an unknown field, no price at all, or a price without `contextTokens`
- **THEN** the door exits 2 with the cause on stderr and never listens

#### Scenario: An output folder that cannot be written

- **WHEN** `/out` cannot be written
- **THEN** the door exits 2 before `GET /ready` answers

#### Scenario: SIGTERM

- **WHEN** the door gets SIGTERM with one response under way
- **THEN** it stops accepting, waits up to 5 seconds, writes the usage file and exits 0
