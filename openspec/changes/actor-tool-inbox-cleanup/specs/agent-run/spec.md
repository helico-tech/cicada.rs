## MODIFIED Requirements

### Requirement: An actor answers a tool

The ready-made tool provider SHALL send each call of a tool to the actor the host's closure names, with a reply route
to an inbox actor of the call's own, SHALL answer the first reply as the tool's result or error, and SHALL answer a
tool error when no reply comes within the tool's limit; an inbox SHALL keep its first reply, ignore later ones, and
stop itself after the limit and ten minutes. The provider SHALL create a call's inbox and send it its expiry so that a
dropped request cannot leave the one without the other, and SHALL say in the tool error when the limit passed while it
could not read the inbox.

#### Scenario: A reply

- **WHEN** the agent calls `lookup` and the target replies `{"type": "result", "value": {"status": "shipped"}}`
  within the limit
- **THEN** the tool's result is `{"status": "shipped"}`

#### Scenario: An error reply

- **WHEN** the target replies `{"type": "error", "message": "no such order"}`
- **THEN** the agent gets a tool error with the text `no such order`

#### Scenario: No reply

- **WHEN** the target does not reply within the tool's limit of 30 seconds
- **THEN** the agent gets a tool error saying no answer came within 30 seconds, and the inbox stops itself ten
  minutes later

#### Scenario: A late reply

- **WHEN** the target replies after the limit passed, or replies a second time
- **THEN** the call's answer does not change: a second reply is ignored, a late reply that is the inbox's first is
  kept in its state but not read, as the call has ended, and the inbox stops itself at its expiry

#### Scenario: A reply after the expiry

- **WHEN** the target replies after the inbox stopped itself
- **THEN** the target's turn fails, as a send to an absent actor does, and the rustdoc tells targets to reply from a
  turn of their own when their work must stand

#### Scenario: An inbox without its expiry

- **WHEN** the delayed `expire` send to a new inbox fails
- **THEN** the inbox is deleted, the cause is logged, and the agent gets a tool error

#### Scenario: A request dropped while its inbox is made

- **WHEN** the request of a call is dropped after its inbox is created and before its expiry is sent (the door's
  connection closes)
- **THEN** the inbox still gets its expiry and stops itself after the limit and ten minutes

#### Scenario: An inbox that cannot be read

- **WHEN** the limit passes while the last read of the call's inbox failed, or its state could not be decoded
- **THEN** the agent gets a tool error saying the call's inbox could not be read and pointing to the node's log, not
  that no answer came
