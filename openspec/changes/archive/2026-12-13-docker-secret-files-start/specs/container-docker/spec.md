## MODIFIED Requirements

### Requirement: Docker writes secret files through the container's stdin

`start_with_files` on Docker SHALL attach to stdin, start the container, write each file's mode, length and path and
then its bytes, then an end line, close its side of stdin and return, without waiting for the attach to end, which
Docker may hold open until the container stops. When stdin ends before the end line, the container SHALL exit 1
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

#### Scenario: A long-running container

- **WHEN** twenty containers made with `secret_files`, whose command runs for minutes, are started, nineteen with a
  secret file and one with no files
- **THEN** each start returns within 10 seconds, each container is running, and each wrote its file and saw stdin end
