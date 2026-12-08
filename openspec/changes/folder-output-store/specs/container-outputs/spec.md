## ADDED Requirements

### Requirement: A folder store keeps outputs in files

`FolderOutputStore::new(root)` SHALL implement `OutputStore` on files in `<root>/containers/<safe name>/`, where the
safe name is the container name's first 64 characters in lower case, `-`, and the first 16 hex digits of the SHA-256 of
the name. It SHALL pass `check_output_store`, and `folder(container)` SHALL give that folder. Reads of a folder that
does not exist SHALL give nothing stored, and the first write SHALL make it.

#### Scenario: The conformance check

- **WHEN** a host runs `check_output_store` against a `FolderOutputStore` on an empty folder
- **THEN** the check passes

#### Scenario: Names that differ only in case

- **WHEN** a host puts a file under the container `Job` and another under `job`, on a case-insensitive file system
- **THEN** each container reads back its own file

#### Scenario: A container's folder

- **WHEN** a host asks `folder("Job")` of a store on `/srv/outputs`
- **THEN** it gets `/srv/outputs/containers/job-ad617a0fdd57e3f4`

#### Scenario: A missing root

- **WHEN** a host reads from a store whose root does not exist, then appends a page
- **THEN** the reads give no cursor, no lines and no files, and the append makes the folders and stores the page

### Requirement: One process writes a folder store's root

`FolderOutputStore` SHALL guard its writes within one process, with locks that every store value on the root in that
process shares. It SHALL support one writing process per root: one node, or every writer of the root pinned to the
node that has it. A root on a mount shared by several nodes is not supported: there the `OutputStore` promise that the
append guard holds also on other nodes SHALL NOT apply.

#### Scenario: Two store values on one root

- **WHEN** two `FolderOutputStore::new(root)` values in one process append to one container with the same `after` at
  once
- **THEN** one append stores its page and the other fails with `Conflict`

### Requirement: Folders written before stay readable

The store SHALL read a container folder that holds `logs.ndjson`, one JSON record per append with `next` and `lines`;
`files.json`, each cleaned path with its `size`, `mode` and `sha256`; and `blobs/<sha256>` with the contents. A
`files.json` that is not JSON or names a malformed hash SHALL fail with `Other`, in a message without a host path.

#### Scenario: A folder from an earlier host

- **WHEN** a folder in that layout exists under the safe name of `factory-run-a-1`
- **THEN** `log_end`, `read_logs`, `files` and `read_file` give its cursor, lines and files

#### Scenario: A damaged index

- **WHEN** `files.json` names the hash `../x`
- **THEN** `read_file` fails with `Other` and reads nothing outside the folder

### Requirement: A cut-off write is never read

A log append SHALL write one synced line. The store SHALL read the log up to the first line that is not a whole record,
and the next append SHALL drop the rest. A file and `files.json` SHALL be written to a temp file, synced and renamed
into place, so a crash leaves the old contents or the new.

#### Scenario: A crash in an append

- **WHEN** the log ends in half a record after a crash
- **THEN** `log_end` gives the cursor and line count of the whole records, and the next append replaces the half record

### Requirement: Retention removes old container folders

With `with_retention_days(days)`, `expire()` SHALL remove each container folder whose last write, the newest change of
its `logs.ndjson` or `files.json` or else of the folder, is at least `days` days old, and SHALL give how many it
removed. It SHALL touch only real folders in `containers/` with a name the store makes, and without a retention SHALL
remove nothing.

#### Scenario: Old and fresh outputs

- **WHEN** a store with 30 days runs `expire` over one container last written 31 days ago and one 29 days ago
- **THEN** the first container's folder is gone, the second is kept, and `expire` gives 1

#### Scenario: Unknown entries

- **WHEN** `containers/` also holds a file, a link and a folder named `notes`, all older than the retention
- **THEN** `expire` leaves them

#### Scenario: No retention

- **WHEN** a store without `with_retention_days` runs `expire`
- **THEN** nothing is removed and it gives 0
