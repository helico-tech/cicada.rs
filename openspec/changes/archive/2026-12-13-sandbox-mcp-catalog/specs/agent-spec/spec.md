## ADDED Requirements

### Requirement: A run's tools from MCP servers

A spec SHALL ask for tools of the catalog's MCP servers by `<server>/<tool>`; the spec's own check SHALL refuse a bad
name with `tool.name` and a `command` spec's tools with `tool.harness`; the catalog SHALL refuse to load a server it
cannot check or a tool without marks, SHALL refuse a server or tool it does not list with `tool.unknown`, SHALL count
each tool's marks in the trifecta rule, and the resolved run SHALL hold the servers and their tools.

#### Scenario: A listed tool

- **WHEN** a spec asks for `github/create_issue`, which the catalog lists and marks `[untrusted, exit]`
- **THEN** the resolved run holds the server `github` with that tool

#### Scenario: A bad tool name

- **WHEN** a spec asks for a tool named `github` or `github/create issue`
- **THEN** it is refused with the rule `tool.name`

#### Scenario: An unknown tool

- **WHEN** a spec asks for a tool or a server the catalog does not list
- **THEN** it is refused with the rule `tool.unknown`

#### Scenario: A tool that brings all three

- **WHEN** a spec asks for a tool the catalog marks `private`, `untrusted` and `exit`
- **THEN** it is refused with the rule `trifecta`, naming the tool

#### Scenario: A bad server

- **WHEN** the catalog has a server named `app`, a bad URL or secret name, no tools, a bad tool name, a tool whose
  `mcp__door__<server>__<tool>` is over 64 characters, or a tool without marks
- **THEN** making the catalog fails with the cause

#### Scenario: A command run with tools

- **WHEN** a `command` spec asks for a tool
- **THEN** it is refused with the rule `tool.harness`
