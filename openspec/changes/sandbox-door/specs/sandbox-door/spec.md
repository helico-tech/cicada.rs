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

The door SHALL refuse a path other than messages and token counting, a model not in its config, a tool of a server
type, an MCP server or a code execution container its config does not allow, and a content source of type `url` or
`file`.

#### Scenario: A server tool

- **WHEN** a request lists a tool of type `web_search_20250305` and the config allows no server tool
- **THEN** the door answers 403 and sends nothing upstream

#### Scenario: A URL source

- **WHEN** a tool result in `messages` holds an image whose `source` has `type` `url`
- **THEN** the door answers 403 and sends nothing upstream

#### Scenario: Another endpoint

- **WHEN** a request goes to `/v1/files`
- **THEN** the door answers 404

### Requirement: The door streams, counts and keeps to the budget

The door SHALL pass a response through as it streams, count its usage and cost, refuse every request after the cost
reaches the budget, and write its usage to `/out/usage.json`.

#### Scenario: A streamed response

- **WHEN** the upstream streams a message in ten pieces with 100 input and 50 output tokens
- **THEN** the client gets the pieces as they come, and the usage file counts 100 input and 50 output tokens

#### Scenario: The budget is spent

- **WHEN** a response brings the cost to the budget
- **THEN** the next request answers 403 without reaching the upstream, and the usage file says `budgetExceeded`

#### Scenario: Ready

- **WHEN** the door has read its config and key
- **THEN** `GET /ready` answers 204 without a token
