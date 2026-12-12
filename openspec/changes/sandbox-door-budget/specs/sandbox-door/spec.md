## ADDED Requirements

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

- **WHEN** `door.json` has no `budget`, or one of 0 or below
- **THEN** the door exits 2 with the cause on stderr and never listens
