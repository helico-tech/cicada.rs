## ADDED Requirements

### Requirement: A config file error never quotes the file

An error about a config file that does not parse SHALL name the file and, where known, the line and column, and SHALL
contain no part of the file's text, in any of its printed forms (plain, alternate and debug).

#### Scenario: An unquoted token

- **WHEN** the config file holds `token = s3cret`
- **THEN** the error names the file, the line and the column, and none of its printed forms contains `s3cret`

#### Scenario: A value of the wrong type

- **WHEN** the config file holds `headers = "s3cret"`
- **THEN** the error names the file and contains no `s3cret` in any printed form
