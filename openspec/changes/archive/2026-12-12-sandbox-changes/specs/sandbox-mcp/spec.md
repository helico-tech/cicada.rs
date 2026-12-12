## ADDED Requirements

### Requirement: Bounded answers of the built-in tools

A refused `submit_result` SHALL return each problem cut at 1 KiB, and a request line too deep to parse SHALL be
answered with its `id` when a flat scan finds one.

#### Scenario: A large wrong value

- **WHEN** `submit_result` gets a 1 MiB string where the schema wants a number
- **THEN** its problem is at most 1 KiB

#### Scenario: A request nested too deep

- **WHEN** a `tools/call` line nests its arguments 200 levels deep, with an `"id": 3` inside them, before its
  top-level `"id": 7`
- **THEN** the server answers `-32700` with `id` 7
