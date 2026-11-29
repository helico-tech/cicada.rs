## ADDED Requirements

### Requirement: Docker wraps the entrypoint of a container with secret files

With `secret_files`, the Docker runtime SHALL create the container with stdin open once and an entrypoint that runs
a constant `/bin/sh` script, followed by the command Docker would otherwise run: the spec's entrypoint or the image's,
then the spec's command, or the image's only when the spec sets no entrypoint. The script SHALL write each file it
reads from stdin with its mode, then run the command in its place.

#### Scenario: The image's command is kept

- **WHEN** a spec with `secret_files` sets no entrypoint and no command
- **THEN** the wrapper runs the image's entrypoint and command after writing the files

#### Scenario: Nothing to run

- **WHEN** a spec with `secret_files` sets no command and its image has neither an entrypoint nor a command
- **THEN** `create` fails with `InvalidSpec`

### Requirement: Docker writes secret files through the container's stdin

`start_with_files` on Docker SHALL attach to stdin, start the container, write each file's mode, length and path and
then its bytes, then an end line, and close stdin. When stdin ends before the end line, the container SHALL exit 1
before its command runs. Contents SHALL never be put into the container's config, its command line or its logs.

#### Scenario: A hardened container gets its files on a tmpfs

- **WHEN** a container with `read_only_root`, a tmpfs at `/run/secrets` owned by uid 1000 and user `1000:1000` is
  started with two files
- **THEN** its command reads both files with their modes, the folder is a tmpfs, and `docker diff` lists no file
  below `/run/secrets`

#### Scenario: The stream breaks

- **WHEN** stdin of a container made with `secret_files` closes before the end line
- **THEN** the container exits 1 and its command does not run

#### Scenario: A tmpfs the user cannot write

- **WHEN** a container's user cannot write its tmpfs, and it is started with a file there
- **THEN** the container exits 1, its command does not run, and its logs name the file
