## ADDED Requirements

### Requirement: A spec chooses when its image is pulled

`ContainerSpec` SHALL have `pull`, a `PullPolicy` of `IfMissing` (the default), `Never` or `Always`. It SHALL act only
when `create` makes a container; `create` of an existing container SHALL pull nothing.

#### Scenario: The default

- **WHEN** a caller makes `ContainerSpec::new("job-1", "alpine:3")`
- **THEN** its `pull` is `IfMissing`

#### Scenario: An existing container

- **WHEN** `create` is called with `Always` for a name that already has a container
- **THEN** it returns `Ok` and pulls nothing

### Requirement: A spec can set namespaced sysctls

`ContainerSpec` SHALL have `sysctls`, empty by default. Every runtime SHALL fail `create` with `InvalidSpec`, before
anything is made, for an empty name, or a name or value with whitespace, `=` or a control character.

#### Scenario: A bad name

- **WHEN** `create` is called with the sysctl `net.ipv4 .ip_forward=0`
- **THEN** it fails with `InvalidSpec` and makes nothing, on the fake and on Docker
