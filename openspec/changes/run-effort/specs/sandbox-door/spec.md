## MODIFIED Requirements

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
