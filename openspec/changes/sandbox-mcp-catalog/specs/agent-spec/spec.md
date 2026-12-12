## ADDED Requirements

### Requirement: A run's tools from MCP servers

A spec SHALL ask for tools of the catalog's MCP servers by `<server>/<tool>`; the catalog SHALL refuse a server or
tool it does not list with `tool.unknown`, SHALL check each server when it is made, SHALL count each tool's marks in
the trifecta rule, a tool counting as `private`, `untrusted` and `exit` unless the catalog marks it otherwise, and
SHALL give the run the servers and their tools; a `command` spec with tools SHALL be refused with `tool.harness`.

#### Scenario: A listed tool

- **WHEN** a spec asks for `github/create_issue`, which the catalog lists and marks `[untrusted, exit]`
- **THEN** the resolved run holds the server `github` with that tool

#### Scenario: An unknown tool

- **WHEN** a spec asks for a tool or a server the catalog does not list
- **THEN** it is refused with the rule `tool.unknown`

#### Scenario: An unmarked tool

- **WHEN** a spec asks for a tool the catalog lists without marks
- **THEN** it is refused with the rule `trifecta`, naming the tool

#### Scenario: A bad server

- **WHEN** the catalog has a server named `app`, `cicada` or `door`, a URL its door would refuse, or no tools
- **THEN** making the catalog fails with the cause

#### Scenario: A command run with tools

- **WHEN** a `command` spec asks for a tool
- **THEN** it is refused with the rule `tool.harness`
