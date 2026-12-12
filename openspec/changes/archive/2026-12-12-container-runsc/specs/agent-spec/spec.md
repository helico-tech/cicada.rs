## ADDED Requirements

### Requirement: The catalog names an image's runtime

An image of the agents' catalog MAY name an OCI runtime, which SHALL be set on that run's agent container; a spec
SHALL NOT name one.

#### Scenario: An image under runsc

- **WHEN** the catalog's image names the runtime `runsc` and a run uses it
- **THEN** the agent container's spec has the runtime `runsc`

#### Scenario: A malformed runtime in the catalog

- **WHEN** the catalog's image names the runtime `run sc`
- **THEN** building the catalog fails with a `CatalogError` naming the image

#### Scenario: A spec that names a runtime

- **WHEN** a run spec has a field `runtime`
- **THEN** it is refused as a field the spec does not know
