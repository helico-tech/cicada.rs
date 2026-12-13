## ADDED Requirements

### Requirement: The catalog names the app's tools

The catalog SHALL read an optional `app` section with the URL of the node's tool route, which MAY be plain HTTP, a
required secret and the app's tools with their marks, SHALL resolve a spec's `app/<tool>` from it, and SHALL refuse
with `tool.unknown` an app tool it does not list.

#### Scenario: An app tool

- **WHEN** the catalog's `app` section lists `lookup` with the mark `private` and a spec asks for `app/lookup`
- **THEN** the run's policy holds the app's server with `lookup`, and the mark `private` among the run's marks

#### Scenario: No secret

- **WHEN** the catalog's `app` section has no secret
- **THEN** the catalog fails to load, naming the section

#### Scenario: An app tool the catalog does not list

- **WHEN** a spec asks for `app/delete`, and the catalog's `app` section does not list it, or the catalog has no `app`
  section
- **THEN** the run is refused with `tool.unknown`
