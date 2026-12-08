## ADDED Requirements

### Requirement: A permit pool can be ensured

`Permits::ensure` SHALL create the pool with the given state, or, when it exists, send it `Resize` with the state's
capacity, and SHALL return true only when it created the pool. The resize SHALL follow the rule of `Resize`: a shrink
revokes nothing, and each call resets the capacity, also one an operator set. An existing pool SHALL keep the queue
bound it was created with. A refused create or send SHALL be the error of the call.

#### Scenario: A new pool

- **WHEN** `ensure` runs for a pool that does not exist
- **THEN** it returns true, and the pool has the given capacity and queue bound

#### Scenario: A lower capacity

- **WHEN** `ensure` runs with capacity 2 for a pool of capacity 4 with four holders and a waiting request
- **THEN** it returns false, the capacity is 2, the four holders keep their permits, and the waiting request is granted
  only once fewer than 2 hold

#### Scenario: A pause by an operator

- **WHEN** an operator paused a pool of capacity 4 with `Resize` to 0, and a node starts and runs `ensure` with
  capacity 4
- **THEN** the pool's capacity is 4 again

#### Scenario: Another queue bound

- **WHEN** `ensure` runs with `maxWaiting` 10 for a pool created with 100
- **THEN** the pool keeps `maxWaiting` 100

#### Scenario: Two nodes at once

- **WHEN** two calls of `ensure` with the same state run at once for a pool that does not exist
- **THEN** exactly one returns true, and the pool has that state
