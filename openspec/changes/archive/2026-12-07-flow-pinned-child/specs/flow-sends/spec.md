## ADDED Requirements

### Requirement: A send pins the actor it creates

`Target::pinned_to` SHALL make a send, a request or a flow request that creates its target create it pinned to the
given node, in the commit that saves the entry. The pin SHALL NOT be saved in the journal, and replay SHALL NOT check
it. A pinned target that the send does not create SHALL be refused as a misuse, and a pin out of bounds SHALL be
refused at the commit.

#### Scenario: A pinned child

- **WHEN** a flow sends to `Target::child(&job, &initial).pinned_to(node)`
- **THEN** the child is created pinned to `node`

#### Scenario: Replay

- **WHEN** the flow runs again after that commit
- **THEN** nothing is created again, and the journal entry holds no pin

#### Scenario: A pin without a create

- **WHEN** a flow sends to `Target::existing(&actor).pinned_to(node)`
- **THEN** the turn fails permanently without new actor effects or progress, naming the send that pins a target it
  does not create

#### Scenario: A pin out of bounds

- **WHEN** a flow sends to a created target pinned to an id of 201 characters
- **THEN** the turn fails permanently without new actor effects or progress, also when the target exists
