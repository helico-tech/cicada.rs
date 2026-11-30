## ADDED Requirements

### Requirement: The OpenAPI document describes the token check

The OpenAPI document SHALL declare a bearer security scheme and give every operation the scope it needs from the same
route table that `serve`'s token check uses: `worker` for the routes a worker needs, `operator` for the others, none
for the open routes. Every operation that needs a token SHALL describe the answer 401, and every operation that needs
`operator` also 403, as `application/problem+json`.

#### Scenario: A client generated from the document knows the token

- **WHEN** a client reads the operation `POST /leases` in the document
- **THEN** its security names the scheme `bearer` with the scope `worker`, and it describes 401 as a problem and no 403

#### Scenario: An operator route describes both refusals

- **WHEN** a client reads the operation `DELETE /actors/{type}/{key}` in the document
- **THEN** its security names the scheme `bearer` with the scope `operator`, and it describes 401 and 403 as problems

#### Scenario: The document and the check use one table

- **WHEN** a route is added to the routes a worker token reaches
- **THEN** the token check of `serve` and the document both change, and the committed document is out of date until it
  is rewritten

#### Scenario: The health check is open

- **WHEN** a client reads `GET /health` in the document
- **THEN** its security is empty and it describes no 401 or 403

### Requirement: The OpenAPI document lists the problem types

The `type` of the `Problem` schema SHALL list every problem type the API returns as examples, without an enum.

#### Scenario: A new problem type does not break an older client

- **WHEN** a later version adds a problem type
- **THEN** the document adds it to the examples of `Problem.type`, and a client generated from an older document still
  decodes the problem
