## ADDED Requirements

### Requirement: A subscriber's deliveries can be retried

`TopicMsg::Subscribe` SHALL take an optional retry policy, none by default. The topic SHALL store it with the
subscriber and SHALL send each delivery to that subscriber with that policy. A repeated `Subscribe` SHALL replace the
policy, and `Unsubscribe`, or the topic dropping the subscriber, SHALL remove it. Stored state and `Subscribe`
messages without a policy SHALL still decode.

#### Scenario: A subscriber that fails twice

- **WHEN** a subscriber subscribed with at most 3 attempts fails its first two turns of a delivered message
- **THEN** its third turn handles the message, and nothing reaches the dead letters

#### Scenario: No policy

- **WHEN** a subscriber subscribed without a policy fails its turn of a delivered message
- **THEN** the message fails at once, as before

#### Scenario: Subscribe again without a policy

- **WHEN** a subscriber with a policy subscribes again without one
- **THEN** it keeps its place among the subscribers, and its next delivery has no retry

#### Scenario: Unsubscribe or a dropped subscriber

- **WHEN** a subscriber with a policy unsubscribes, or the topic drops it after a failed `Deliver`
- **THEN** the stored state holds no policy for it

#### Scenario: Old state

- **WHEN** a topic's stored state has subscribers and no `retries`
- **THEN** it decodes, and its deliveries have no retry
