## ADDED Requirements

### Requirement: The door's egress proxy

The door SHALL serve an HTTP `CONNECT` proxy behind the run token for the hosts its config lists, by name and port,
SHALL resolve each name itself and connect only to the addresses it checked, SHALL allow only global addresses, and
private ones where the host's entry allows them, and SHALL refuse plain HTTP, counting each refusal by its rule and the
tunnels it opened.

#### Scenario: A listed host

- **WHEN** the agent asks `CONNECT registry.example.com:443` with the run token and the config lists that host
- **THEN** the door answers `200` and relays the connection both ways without reading it

#### Scenario: An unlisted host

- **WHEN** the agent asks a name or a port the config does not list, or an IP address
- **THEN** the door answers `403` with the rule `egressHost`, and counts the name among the refused hosts

#### Scenario: A private address

- **WHEN** a listed name resolves only to a private address and its entry does not allow private addresses
- **THEN** the door answers `403` with the rule `egressPrivate` and opens no connection

#### Scenario: Plain HTTP

- **WHEN** the agent sends a request in absolute form, such as `GET http://example.com/`
- **THEN** the door answers `403` with the rule `egressPlainHttp`

#### Scenario: A wrong token

- **WHEN** the agent asks `CONNECT` with a `Proxy-Authorization` whose password is not the run token
- **THEN** the door answers `407` with the rule `egressToken`; without the header it answers `407` and counts nothing

#### Scenario: Too many tunnels

- **WHEN** the agent asks a 65th tunnel while 64 are open
- **THEN** the door answers `503` with the rule `egressBusy`

#### Scenario: A name that does not resolve or answer

- **WHEN** a listed name does not resolve, or none of its first 3 allowed addresses answers, each within 10 seconds
- **THEN** the door answers `502` or `504`, and counts no refusal

#### Scenario: A bad entry

- **WHEN** the door's config has an `egress` entry with a bad name or port, or `private` on a `*.` entry
- **THEN** the door exits 2 before it is ready

#### Scenario: The egress usage

- **WHEN** the agent opened tunnels and was refused for some names
- **THEN** the door's `usage.json` holds the tunnels opened and the count per refused name, at most 32 names, each a
  valid name or an IP address
