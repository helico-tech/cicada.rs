## ADDED Requirements

### Requirement: A network can be read without creating it

`ContainerRuntime` SHALL have `inspect_network(name)`, which SHALL return the network named exactly `name` as a
`NetworkInfo` with its `internal` and `isolated` flags and its labels, and `None` when there is none. It SHALL create
and change nothing. Its default implementation SHALL fail with `Unsupported`.
`NetworkInfo::new(name)` SHALL make one with both flags false and no labels. The fake SHALL answer from the specs it
stored at `ensure_network`.

#### Scenario: A missing network

- **WHEN** `inspect_network` is called for a name that has no network
- **THEN** it returns `None`, and the name still has no network afterwards

#### Scenario: An isolated network with a label

- **WHEN** a network was ensured with `internal`, `isolated` and the label `work=w1`, and `inspect_network` reads it
- **THEN** it reports `internal` and `isolated` true and the label `work=w1`

#### Scenario: A runtime written before inspect_network

- **WHEN** a host's own runtime implements every required method, and `inspect_network` is called on it
- **THEN** it compiles, and the call fails with `Unsupported`
