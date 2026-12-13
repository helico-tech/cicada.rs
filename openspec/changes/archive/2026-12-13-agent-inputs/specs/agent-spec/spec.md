## ADDED Requirements

### Requirement: A spec can name stored inputs

A `RunSpec` SHALL accept `storedInputs`, each a name in `/in` and a reference `{outputs, path}` to a file of an earlier
run's `/out`, and its own check SHALL refuse a name that breaks the input rules or is also in `inputs`, an `outputs`
that is not a container name, a path that is not 1 to 8 names joined by `/`, and more than 16 stored inputs.

#### Scenario: A stored input that names an input twice

- **WHEN** a spec has the input `task.json` and the stored input `task.json`
- **THEN** its check refuses it with `input.name`

#### Scenario: A path that leaves /out

- **WHEN** a stored input's path is `../secret`
- **THEN** the check refuses it with `input.path`
