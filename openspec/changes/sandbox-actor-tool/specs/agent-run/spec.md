## ADDED Requirements

### Requirement: An actor answers a tool

The ready-made tool provider SHALL send each call of a tool to the actor the host's closure names, with a reply route
to an inbox actor of the call's own, SHALL answer the first reply as the tool's result or error, and SHALL answer a
tool error when no reply comes within the tool's limit; an inbox SHALL stop itself after the limit and one minute.

#### Scenario: A reply

- **WHEN** the agent calls `lookup` and the target replies `{"result": {"status": "shipped"}}` within the limit
- **THEN** the tool's result is `{"status": "shipped"}`, and the inbox is deleted

#### Scenario: An error reply

- **WHEN** the target replies `{"error": "no such order"}`
- **THEN** the agent gets a tool error with the text `no such order`

#### Scenario: No reply

- **WHEN** the target does not reply within the tool's limit of 30 seconds
- **THEN** the agent gets a tool error saying no answer came within 30 seconds, and the inbox stops itself a minute
  later

#### Scenario: A late reply

- **WHEN** the target replies after the limit passed
- **THEN** the reply lands in the inbox, which changes nothing and stops itself at its expiry
