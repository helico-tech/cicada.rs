## ADDED Requirements

### Requirement: A member bounds a probe that hangs

With `MemberSettings::with_probe_timeout`, a member SHALL drop a probe that has not answered within the timeout and
send no offer in that round. It SHALL log once when probes start to time out, and once when a probe answers again in
time. A zero timeout SHALL be refused. Without a timeout, a member SHALL wait for its probe as before.

#### Scenario: A probe that hangs

- **WHEN** a member has a probe timeout of 5 seconds, and its probe answers with a capacity in the first round and
  never completes after that
- **THEN** the pool gets one offer, each later round ends 5 seconds after its probe started with no offer, and the
  pool marks the node silent after its silence time

#### Scenario: Logged once each way

- **WHEN** the probe times out in three rounds, and then answers in time
- **THEN** the member logs one warning that its probe times out, and then one line that it answers again

#### Scenario: A zero timeout

- **WHEN** a host builds `MemberSettings` with a probe timeout of zero
- **THEN** it is refused

#### Scenario: No timeout

- **WHEN** a member has no probe timeout and its probe answers with a capacity after one minute
- **THEN** the member waits for it and sends the offer
