## ADDED Requirements

### Requirement: A run's server tools

A `claudeCode` spec SHALL ask for server tools by the names of the catalog's LLM section; the catalog SHALL refuse an
unknown one with `llm.serverTool`, SHALL give the run's door their type prefixes, and SHALL count their marks in the
trifecta rule, each server tool counting as an `exit` and, unless the catalog marks it otherwise, as `untrusted`.

#### Scenario: A server tool the catalog names

- **WHEN** a `claudeCode` spec asks for `web_search` and the catalog names it
- **THEN** the run's door lets `web_search` server tools through

#### Scenario: An unknown server tool

- **WHEN** a `claudeCode` spec asks for a server tool the catalog does not name
- **THEN** it is refused with the rule `llm.serverTool`

#### Scenario: A server tool with private data

- **WHEN** a spec asks for `web_search` with its default marks and names a mount with its default marks
- **THEN** it is refused with the rule `trifecta`, naming the mount and the server tool

#### Scenario: A bad server tool in the catalog

- **WHEN** the catalog's LLM section has a server tool key with an upper-case letter, or `web` beside `web_search`
- **THEN** making the catalog fails with the cause

#### Scenario: A host's policy gives a bad server tool

- **WHEN** a host's own policy resolves a server tool name the key rule refuses
- **THEN** the run is refused with the rule `llm.invalid` before its door starts
