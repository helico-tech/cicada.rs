## ADDED Requirements

### Requirement: Docker follows the pull policy

With `Never`, the Docker runtime SHALL fail `create` with `ImageNotFound` for a missing image and contact no registry.
With `Always`, it SHALL pull before every create that makes a container, and a failed pull SHALL fail the create with
the pull's error, never falling back to a local image.

#### Scenario: Never with a missing image

- **WHEN** `create` is called with `Never` for an image that is not on the machine
- **THEN** it fails with `ImageNotFound` and nothing is pulled

#### Scenario: Always with a local-only image

- **WHEN** `create` is called with `Always` for an image that exists only on the machine
- **THEN** it fails, as the pull fails; with `IfMissing` the same image creates

### Requirement: Docker passes the sysctls

The Docker runtime SHALL pass `sysctls` as the container's sysctls, and a name Docker refuses SHALL fail `create`
with `InvalidSpec`.

#### Scenario: ip_forward off

- **WHEN** a container is created with the sysctl `net.ipv4.ip_forward=0` and started
- **THEN** its `/proc/sys/net/ipv4/ip_forward` reads `0`

#### Scenario: A sysctl Docker refuses

- **WHEN** `create` is called with the sysctl `vm.swappiness=10`
- **THEN** it fails with `InvalidSpec`
