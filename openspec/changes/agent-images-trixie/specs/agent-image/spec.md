## ADDED Requirements

### Requirement: The images' git reads a reftable mirror

The `command` and `claude-code` targets of `images/agent/Dockerfile` SHALL be built on Debian trixie, so that the
runner and the changes step clone a run's mirror made with `--ref-format=reftable`.

#### Scenario: A reftable mirror

- **WHEN** a command run with changes on the `command` image, and one on the `claude-code` image, checks a commit out of
  a bare mirror made with `--ref-format=reftable`, with two branches whose names differ only in case, and writes
  `git rev-parse HEAD` as its result
- **THEN** each answers `completed`, with that commit as its result and as its changes' base
