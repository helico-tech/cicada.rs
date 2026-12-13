## MODIFIED Requirements

### Requirement: The door lets through only what the run may use

The door SHALL answer a path other than messages, token counting, `/ready` and its MCP endpoint `/mcp` with 404, and
SHALL refuse, on the two LLM endpoints, a model without a price, a top-level field, a message key, a beta, a content
block type or a block key outside its lists, a tool of a server type its config does not allow, a server tool's blocks,
an MCP server, a `source` that is not inline and a `file_id` in a block or its `source`, and SHALL forward the body it
checked.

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

## ADDED Requirements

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
