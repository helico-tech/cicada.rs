## MODIFIED Requirements

### Requirement: Releases publish versioned portable fixtures

From this change onward, each new release SHALL include `cicada-fixtures-vX.Y.Z.tar.gz` beside the consumer skill.
It SHALL contain the five format-1 fixture files and tag provenance under `cicada-fixtures/`, with stable unique case
names. JSON inputs and bodies SHALL be strings that preserve numeric lexemes when the outer document is parsed.

#### Scenario: Exact tag contents

- **WHEN** the fixture archive is packaged with dirty or unrelated files in the caller's checkout
- **THEN** only the five regular fixture blobs at the tag commit and its derived SOURCE are included
- **AND** the only members are the root directory and `canonical.json`, `contracts.json`, `leases.json`, `status.json`,
  `worker.json` and `SOURCE.json` beneath it; SOURCE names repository, tag, full commit and workspace version
- **AND** a missing/extra file, nonregular mode, unsupported format or tag/workspace mismatch refuses packaging
- **AND** packaging the same tag again produces the same bytes with fixed archive metadata and verified read-back

#### Scenario: Numeric input survives loading the fixtures

- **WHEN** a port loads a case with `1.0`, `-0` or an i64 extreme in its JSON input
- **THEN** the outer fixture exposes that input as text, without rounding or converting it to the port's default number

## ADDED Requirements

### Requirement: The worker rules and the conformance app are fixtures

`fixtures/worker.json` SHALL list the rules W1–W12 of ADR 0089 by id, title and source ADRs, and SHALL hold the
conformance app: the contract of `conformance.probe` as text, its hash, one sentence per message and the start-up
steps. The fixture tests SHALL check the ids against ADR 0089 and the contract's hash and validity.

#### Scenario: A port implements the conformance app

- **WHEN** a worker author reads `app` in `fixtures/worker.json`
- **THEN** it finds the contract text, the hash its worker must register and lease with, and what `Ping`, `Sleep`,
  `Fail` and `Send` do

#### Scenario: A rule is added

- **WHEN** ADR 0089 gains a rule `W13`
- **THEN** the fixture test fails until `fixtures/worker.json` lists it
