# container-runtime Specification

## Purpose
The optional crate `cicada-containers` gives a container runtime trait in which every call is safe to repeat, its
types and errors, and a fake for tests, so applications that run containers from actors share one layer (ADR 0056).

## Requirements

### Requirement: A container runtime trait outside the core

The workspace SHALL provide the crate `cicada-containers` with a `ContainerRuntime` trait, the types `ContainerSpec`,
`ContainerStatus`, `NetworkSpec`, `VolumeSpec`, `CopyFile` and `Label`, and one error type `ContainerError`. The trait
SHALL be usable as a trait object (`Arc<dyn ContainerRuntime>`). The trait and its types SHALL name no type of a
Docker client library. No other library crate of the workspace SHALL depend on `cicada-containers`; only
examples and tests may (ADR 0056).

#### Scenario: A host picks its runtime at run time

- **WHEN** a host holds an `Arc<dyn ContainerRuntime>` that is either the fake or another backend
- **THEN** it calls every method of the trait through that value

#### Scenario: The library crates stay free of the crate

- **WHEN** the gate checks the dependency trees of `cicada`, `cicada-test`, `cicada-axum`, `cicada-client`,
  `cicada-otel`, `cicada-actors` and `cicada-app`
- **THEN** none of them holds `cicada-containers`

### Requirement: Every container call is safe to repeat

Each container method of `ContainerRuntime` SHALL give the same end state when it is called again with the same
arguments. `create` SHALL find an existing container by name and return `Ok` without replacing it. `start` SHALL
return `Ok` and do nothing for a running, exited or failed container, so a container runs at most once. `stop` SHALL
return `Ok` and leave a created container `Created`. `stop` and `remove` SHALL return `Ok` for a missing container.

#### Scenario: A repeated create keeps the first container

- **WHEN** `create` is called twice with specs of the same name
- **THEN** both calls return `Ok` and one container with that name exists, made from the first spec

#### Scenario: A repeated start does not run an exited container again

- **WHEN** `start` is called for a container that has exited
- **THEN** it returns `Ok` and `inspect` still reports the same exit

#### Scenario: Removing what is gone

- **WHEN** `stop` or `remove` is called for a name that has no container
- **THEN** it returns `Ok`

#### Scenario: Stopping a running container

- **WHEN** `stop` is called for a running container
- **THEN** it returns `Ok` and `inspect` reports `Exited` with the code the runtime gave the stopped process

### Requirement: Networks, volumes and sweeps are safe to repeat

`ensure_network` and `ensure_volume` SHALL find an existing network or volume by name and return `Ok`. `sweep` SHALL
remove every container, then every network, then every volume that has the given label, and SHALL return `Ok` when
nothing has it. A network or volume that is still in use SHALL be skipped with its reason while the sweep goes on;
only an unavailable daemon SHALL end a sweep with an error. Its result SHALL name nothing already gone or being
removed by another caller.

#### Scenario: A repeated ensure keeps one network

- **WHEN** `ensure_network` is called twice with the same internal network spec
- **THEN** both calls return `Ok` and one network with that name exists

#### Scenario: A sweep removes by label

- **WHEN** containers, networks and volumes carry the label `run=r1` and others carry `run=r2`, and `sweep` is called
  with `run=r1`
- **THEN** the ones labelled `run=r1` are gone, the others remain, and the result names what was removed

#### Scenario: A sweep skips a network in use

- **WHEN** a network labelled `run=r1` is used by a container without that label, and `sweep` is called with `run=r1`
- **THEN** it returns `Ok`, the network remains, and the result names it as skipped with its reason

#### Scenario: Something is gone before the sweep removes it

- **WHEN** a container, a network or a volume labelled `run=r1` is listed by `sweep` and removed by another caller
  before the sweep removes it, or a container is still being removed by another caller (Docker's 409)
- **THEN** the sweep goes on and returns `Ok`, and that name is neither in its kind's removed list nor in `skipped`

### Requirement: A container's status tells its own exit from the runtime's

`inspect` SHALL report a container as `Missing`, `Created`, `Running`, `Exited` with the program's exit code, or
`Failed` with an optional exit code and a reason when the container did not start, ran out of memory or was lost by
the runtime. A container ended by `stop` SHALL be reported as `Exited`. For a container killed for lack of memory,
the reason SHALL be exactly the crate's constant `OUT_OF_MEMORY`.

#### Scenario: Inspecting a container that never existed

- **WHEN** `inspect` is called for a name that has no container
- **THEN** it returns `Missing`, not an error

#### Scenario: Out of memory on every runtime

- **WHEN** the Docker backend reports a container killed for lack of memory
- **THEN** its status is `Failed` with the reason `OUT_OF_MEMORY`, which the container actor reads as `outOfMemory`

### Requirement: Files are copied only before start

`copy_in` SHALL write the given files into a `Created` container, and SHALL fail with `Conflict` for a container
that is missing, running or ended. Every runtime SHALL fail with `InvalidSpec`, before any write, for a path that is
relative, has a `..` part, names no file once empty and `.` parts are dropped, equals the target of a volume or
bind mount of the container, or lies at or below a tmpfs target with no deeper volume or bind mount.

#### Scenario: Copying into a running container

- **WHEN** `copy_in` is called for a running container
- **THEN** it fails with `Conflict` and no file is written

#### Scenario: Copying onto a mount target

- **WHEN** a created container has a volume at `/work`, and `copy_in` writes `/work` and `/etc/b`
- **THEN** it fails with `InvalidSpec` and writes nothing, on the fake and on Docker, with a read-only or a writable
  root

#### Scenario: Copying onto a tmpfs of a writable root

- **WHEN** a created container has a writable root and a tmpfs at `/scratch`, and `copy_in` writes `/scratch/c`
- **THEN** it fails with `InvalidSpec` and writes nothing, on the fake and on Docker

#### Scenario: One file under two spellings

- **WHEN** `copy_in` writes `/work/./a` and then `/work/a` with other contents
- **THEN** the container holds one file `/work/a`, with the second contents

#### Scenario: Copying to the root path

- **WHEN** `copy_in` writes a file at `/`
- **THEN** it fails with `InvalidSpec` and writes nothing

### Requirement: Errors say whether a retry can help

Every method SHALL fail only with a `ContainerError` whose kind is `DaemonUnavailable`, `Conflict`, `ImageNotFound`,
`InvalidSpec`, `Unsupported` or `Other`. `is_retryable()` SHALL be true only for `DaemonUnavailable`. A call that does
not fit the current state SHALL fail with `Conflict`: `start`, `copy_in` or `logs` on a missing container, and
`ensure_network` on an existing network whose `internal` or `isolated` flag differs. A call the runtime does not
implement, or cannot do for this container, SHALL fail with `Unsupported`: `logs` and `logs_since` of a container
whose log the runtime can never read, and `ensure_network` of an isolated spec on a runtime that cannot isolate.

#### Scenario: Starting a missing container

- **WHEN** `start` is called for a name that has no container
- **THEN** it fails with kind `Conflict` and `is_retryable()` is false

#### Scenario: A follower stops

- **WHEN** a host follows the log of a container whose log driver keeps none, with `logs_since`
- **THEN** the call fails with `Unsupported`, not `Other`

#### Scenario: An existing network with another isolated flag

- **WHEN** an internal network exists without isolation, and `ensure_network` is called for it with `isolated` true
- **THEN** it fails with `Conflict`, and the existing network is unchanged

### Requirement: Secret environment stays hidden

`ContainerSpec` SHALL keep secret environment apart from plain environment. Its `Debug` output SHALL show the names
of the secret variables and never their values. A backend SHALL never pass a secret value on a command line.

#### Scenario: Debug output of a spec with a secret

- **WHEN** a spec with the secret variable `TOKEN=s3cret` is formatted with `{:?}`
- **THEN** the output contains `TOKEN` and does not contain `s3cret`

### Requirement: A spec can grow without breaking callers

`ContainerSpec` SHALL be constructed by `ContainerSpec::new(name, image)` with every other field at its default, and
SHALL be `#[non_exhaustive]` with public fields. The hardening fields (read-only root file system, drop all
capabilities, no new privileges, tmpfs mounts, an init process, a process limit) SHALL be off by default.

#### Scenario: A new spec is plain

- **WHEN** a caller makes `ContainerSpec::new("job-1", "alpine:3")`
- **THEN** it has no command override, no environment, no mounts, the default network and no hardening

### Requirement: A fake runtime for tests

The feature `testing` SHALL provide `FakeRuntime`, an in-memory `ContainerRuntime` that keeps containers, networks
and volumes by name with their labels and states and follows the repeat rules above. A test SHALL be able to end a
running container with a chosen status, set its logs or add timed log lines, paged as on Docker, make the next or
every call of a method fail with a chosen kind and without effect, and read every call in order. The fake SHALL use
no timer, so it runs under paused time.

#### Scenario: Scripted exit

- **WHEN** a test creates and starts `job-1` on the fake and then ends it with exit code 3
- **THEN** `inspect("job-1")` returns `Exited` with code 3 and `calls()` lists `create`, `start` and `inspect` in order

#### Scenario: Scripted failure

- **WHEN** a test makes the next `create` fail with `DaemonUnavailable`
- **THEN** that `create` fails with that kind, no container exists, and the following `create` succeeds

#### Scenario: Scripted log lines

- **WHEN** a test adds three lines to `job-1` at the same time, two on out and one on err, and calls `logs_since`
  with `max_lines` 2 and then with its `next`
- **THEN** the first page holds the first two lines, the second the third, and `logs` returns all three texts

### Requirement: Logs can be read in pages

`logs_since(name, cursor, max_lines)` SHALL return up to `max_lines` log lines after `cursor` (from the first line for
none), each with its time, its stream (out or err) and its text as lossy UTF-8 without the newline, and a cursor to
read on from. Reading with the same cursor again SHALL give the same lines first. Paging to the end SHALL give every
line once, in log order. `max_lines` outside 1 to 1000 SHALL fail with `InvalidSpec`.

#### Scenario: Paging through a log

- **WHEN** a container wrote 50 lines on stdout and stderr in one second, and `logs_since` is called from no cursor
  with `max_lines` 7, each time with the `next` of the page before, until a page has fewer than 7 lines
- **THEN** every line comes back once, in log order, with its stream

#### Scenario: Following a running container

- **WHEN** a host calls `logs_since` with the last `next` while the container writes more lines
- **THEN** each call returns only lines it has not returned before, and an empty page keeps the cursor

#### Scenario: A repeated cursor

- **WHEN** `logs_since` is called twice with the same cursor and `max_lines`, and nothing was written in between
- **THEN** both calls return the same page

#### Scenario: Containers that have no lines to give

- **WHEN** `logs_since` is called for a missing container, and for a created one
- **THEN** the missing one fails with `Conflict`, and the created one gives an empty page

#### Scenario: A page size out of bounds

- **WHEN** `logs_since` is called with `max_lines` 0 or 1001
- **THEN** it fails with `InvalidSpec` before it reads anything

### Requirement: A log cursor is an opaque string

`LogCursor` SHALL be written and read as a string, by `Display` and `FromStr` and by serde, with a JSON schema of a
string, and its form SHALL stay readable across the patch releases of a minor version. A string that is not a
cursor SHALL fail with `InvalidSpec`. A cursor SHALL mean the same on every runtime of the crate.

#### Scenario: A stored cursor

- **WHEN** a host writes `next` to JSON, reads it back and calls `logs_since` with it
- **THEN** the page is the one the original cursor gives

### Requirement: Adding a method keeps other runtimes compiling

`logs_since` SHALL have a default implementation that fails with `Unsupported`, so an implementation of
`ContainerRuntime` outside this repo compiles unchanged. The fake and the Docker backend SHALL implement it.

#### Scenario: A runtime written before logs_since

- **WHEN** a host's own runtime implements every method but `logs_since`, and `logs_since` is called on it
- **THEN** it compiles, and the call fails with `Unsupported`

### Requirement: Files can be copied out within limits

`copy_out(name, path, limits)` SHALL return the regular files at or below `path` of a created, running or ended
container, each whole with its absolute path and mode, or name it in `skipped` with a reason. A file larger than the
bytes left SHALL be skipped and the copy go on. An entry after the first `max_files` SHALL stop the copy and add one
skipped entry for the rest. A zero limit SHALL be `InvalidSpec`, a missing path an empty result, a missing container
`Conflict`.

#### Scenario: Collecting a folder

- **WHEN** an ended container wrote `/out/a` and `/out/sub/b`, and `copy_out("/out")` is called with room for both
- **THEN** it returns both files with their contents and modes, and nothing skipped

#### Scenario: One file too big

- **WHEN** a folder holds files of 10, 20 and 5000 bytes, and `copy_out` is called with `max_bytes` 100
- **THEN** it returns the two small files whole and names the big one in `skipped` with its size

#### Scenario: Too many files

- **WHEN** a folder holds five files, and `copy_out` is called with `max_files` 2
- **THEN** it returns two entries and one more skipped entry, for the folder, saying the rest was not read

#### Scenario: Exactly at the file limit

- **WHEN** a folder holds two files, and `copy_out` is called with `max_files` 2 and room for both
- **THEN** it returns both files and nothing skipped

#### Scenario: A zero limit

- **WHEN** `copy_out` is called with `max_files` 0 or `max_bytes` 0
- **THEN** it fails with `InvalidSpec` before it reads anything

#### Scenario: What is not there

- **WHEN** `copy_out` is called for a path that does not exist, for a missing container, and with a relative path
- **THEN** the first gives an empty result, the second fails with `Conflict`, and the third with `InvalidSpec`

### Requirement: A copy out reads only regular files

`copy_out` SHALL copy only regular files. It SHALL follow no symbolic link, inside the folder or out of it, and SHALL
skip with a reason every link, device, pipe or socket, and every entry whose name is not under `path`.

#### Scenario: Links in the folder

- **WHEN** a folder holds a file `a`, a link to `a` and a link to `/etc/passwd`
- **THEN** `copy_out` returns `a` and names both links in `skipped`

### Requirement: copy_out keeps other runtimes compiling

`copy_out` SHALL have a default implementation that fails with `Unsupported`, so an implementation of
`ContainerRuntime` outside this repo compiles unchanged. The fake and the Docker backend SHALL implement it.

#### Scenario: A runtime written before copy_out

- **WHEN** a host's own runtime implements every method but `copy_out`, and `copy_out` is called on it
- **THEN** it compiles, and the call fails with `Unsupported`

### Requirement: The fake holds files to copy out

`FakeRuntime` SHALL return from `copy_out` the files that `copy_in` wrote and those a test added with `put_file`, in
the order Docker's archive walks a folder, under the same limits and skip rules as the Docker backend. On an ended
container it SHALL leave out files written to a tmpfs.

#### Scenario: A file the program wrote

- **WHEN** a test adds `/out/report.txt` to `job-1` with `put_file` and calls `copy_out("job-1", "/out", …)`
- **THEN** it returns that file with its contents and mode

#### Scenario: A tmpfs after the end

- **WHEN** `job-1` has a tmpfs at `/scratch`, a test adds `/scratch/a` and ends the container, and calls
  `copy_out("job-1", "/scratch", …)`
- **THEN** it returns an empty result

### Requirement: Folders are made only where missing, before start

`make_dirs(name, dirs)` SHALL make each missing named folder with its mode and each missing parent with 0755 in a
`Created` container, and SHALL leave every existing folder as it is, mode and owner included. It SHALL fail before any
write with `Conflict` for a file, or a link to no folder, at a named path or a parent, or a container that is not
`Created`, and with `InvalidSpec` for a mode above 0o7777, one path with two modes, or a path `copy_in` refuses. Its
default SHALL fail with `Unsupported`.

#### Scenario: A folder for a program that does not run as root

- **WHEN** `make_dirs` makes `/out` with mode 0o777 in a created container, twice
- **THEN** both calls return `Ok` and `/out` has mode 0o777

#### Scenario: An existing folder is left alone

- **WHEN** `/data` exists with mode 0o700, and `make_dirs` makes `/data` with mode 0o777 and `/data/new`
- **THEN** it returns `Ok`, `/data` keeps mode 0o700, and `/data/new` has mode 0o777

#### Scenario: A file where a folder was asked

- **WHEN** `/out` is a file, and `make_dirs` makes `/out` or `/out/sub`
- **THEN** it fails with `Conflict`, the file is unchanged and nothing is made

#### Scenario: A named parent keeps its own mode

- **WHEN** `make_dirs` makes `/a/b` and then `/a` with mode 0o777 in one call, where neither exists
- **THEN** `/a` has mode 0o777 and `/a/b` mode 0o755, and the same with the two in the other order

#### Scenario: One path named twice

- **WHEN** `make_dirs` names `/out` twice with mode 0o777, and in another call twice with modes 0o777 and 0o755
- **THEN** the first makes `/out` once with mode 0o777, and the second fails with `InvalidSpec` and makes nothing

#### Scenario: Bad modes and late calls

- **WHEN** `make_dirs` is called with mode 0o10000, and for a running container
- **THEN** the first fails with `InvalidSpec`, the second with `Conflict`, and nothing is made

#### Scenario: A runtime written before make_dirs

- **WHEN** a host's own runtime implements every method but `make_dirs`, and `make_dirs` is called on it
- **THEN** it compiles, and the call fails with `Unsupported`

### Requirement: The runtime reports its processor kind and operating system

`info()` SHALL return a `RuntimeInfo` with the runtime's processor kind `arch` and operating system `os`, in the
spelling of image platforms (`amd64`, `arm64`, `linux`). It SHALL change nothing and be safe to repeat. A runtime that
cannot be reached SHALL fail with `DaemonUnavailable`. `RuntimeInfo` SHALL be `#[non_exhaustive]` with public fields
and a constructor `RuntimeInfo::new(arch, os)`.

#### Scenario: A repeated call changes nothing

- **WHEN** a host calls `info()` twice on a runtime that answers and holds a created container
- **THEN** both calls return the same `arch` and `os`, and the container is still `Created`

### Requirement: info keeps other runtimes compiling

`info` SHALL have a default implementation that fails with `Unsupported`, so an implementation of `ContainerRuntime`
outside this repo compiles unchanged. The fake and the Docker backend SHALL implement it.

#### Scenario: A runtime written before info

- **WHEN** a host's own runtime implements every method but `info`, and `info` is called on it
- **THEN** it compiles, and the call fails with `Unsupported`

### Requirement: The fake reports a scripted processor kind

`FakeRuntime::info` SHALL return `amd64` on `linux` until a test sets another `RuntimeInfo` with `set_info`, SHALL
record each call as `Call::Info`, and SHALL fail as scripted for `Method::Info`.

#### Scenario: A scripted machine and a daemon that stops answering

- **WHEN** a test sets `arm64` on `linux`, makes the next `info` fail with `DaemonUnavailable`, and calls `info` twice
- **THEN** the first call fails with `DaemonUnavailable`, the second returns `arm64` on `linux`, and `calls()` lists
  two `Info` calls

### Requirement: A copy out reads at most a set number of bytes

`copy_out` SHALL stop reading once it has read `CopyLimits::max_read` content bytes of regular files, skipped ones
included,
keep the files it has, and add one skipped entry for the path that says the rest was not read. `CopyLimits::new` SHALL
set `max_read` to four times `max_bytes`.

#### Scenario: One huge file

- **WHEN** a folder holds a small file and then a file larger than `max_read`, and `copy_out` reads it
- **THEN** the small file is kept, the copy stops in the large one, and one skipped entry says the rest was not read

### Requirement: The runtime info names the daemon

`RuntimeInfo` SHALL carry an optional `id` of the runtime instance; `DockerRuntime::info` SHALL fill it from Docker's
`/info` field `ID`.

#### Scenario: The Docker daemon's id

- **WHEN** a host calls `info()` on a `DockerRuntime`
- **THEN** `id` holds the daemon's id, the same for every node that talks to that daemon

### Requirement: An isolated network cannot reach the host

`NetworkSpec` SHALL have `isolated`, false by default, for a network whose containers can reach neither the host nor
its published ports. `ensure_network` of an isolated spec that is not `internal` SHALL fail with `InvalidSpec` and
change nothing. A runtime that cannot make an isolated network SHALL fail `ensure_network` of an isolated spec with
`Unsupported` and SHALL NOT create a network that is less closed. `FakeRuntime` SHALL keep `isolated` with the network.

#### Scenario: Isolated without internal

- **WHEN** `ensure_network` is called with `isolated` true and `internal` false
- **THEN** it fails with `InvalidSpec` and no network exists with that name

#### Scenario: A repeated isolated ensure

- **WHEN** `ensure_network` is called twice with the same internal, isolated spec on `FakeRuntime`
- **THEN** both calls return `Ok`, and the one stored network is isolated

### Requirement: Secret files reach a tmpfs at start

`ContainerSpec` SHALL have `secret_files`, false by default. `ContainerRuntime` SHALL have
`start_with_files(name, files)`, which starts the container `name` and gives it `files` before its command runs. Its
default implementation SHALL call `start` when `files` is empty and SHALL fail with `Unsupported` otherwise. For a
container made with `secret_files`, `start` SHALL act as `start_with_files` with no files.

#### Scenario: Files on a tmpfs

- **WHEN** a container is made with `secret_files` and a tmpfs at `/run/secrets`, and is started with the file
  `/run/secrets/key` of mode `0o400`
- **THEN** its command finds that file with those contents and that mode, owned by the container's user

#### Scenario: A runtime written before start_with_files

- **WHEN** a host's own runtime implements every required method, and `start_with_files` is called on it with one file
- **THEN** it compiles, and the call fails with `Unsupported`; with no files it starts the container

#### Scenario: Started without files

- **WHEN** a container made with `secret_files` is started with `start`
- **THEN** its command runs, with no secret files

### Requirement: A started container gets no secret files

`start_with_files` SHALL return `Ok` for a running, exited or failed container, give it no files and check none of
them, so a container runs at most once.

#### Scenario: Files for a running container

- **WHEN** `start_with_files` is called with a file outside every tmpfs for a container that already runs
- **THEN** it returns `Ok` and writes nothing

### Requirement: Secret files are checked before start

`start_with_files` SHALL fail with `InvalidSpec`, before the container starts, when the container was made without
`secret_files` and `files` is not empty, or when a file breaks a rule: the shared path rule; no control character
and no trailing space in its path; its folder is the target of a tmpfs of the container with no volume or bind mount
at or below that target; a mode of at most `0o777`; at most 16 files, each at most 64 KiB, with distinct paths.

#### Scenario: A file outside a tmpfs

- **WHEN** a container made with `secret_files` is started with the file `/etc/key`
- **THEN** it fails with `InvalidSpec` and the container stays `Created`

#### Scenario: Files without the flag

- **WHEN** a container made without `secret_files` is started with one file
- **THEN** it fails with `InvalidSpec` and the container stays `Created`

### Requirement: Secret file contents stay hidden

No `Debug` output, error message, log line or recorded call of a runtime SHALL contain the contents of a secret file.

#### Scenario: The fake's call log

- **WHEN** the fake is started with a file whose contents are `s3cret`
- **THEN** its recorded call names the path and length, and no output of it contains `s3cret`

### Requirement: A network can be read without creating it

`ContainerRuntime` SHALL have `inspect_network(name)`, which SHALL return the network named exactly `name` as a
`NetworkInfo` with its `internal` and `isolated` flags and its labels, and `None` when there is none. It SHALL create
and change nothing. Its default implementation SHALL fail with `Unsupported`.
`NetworkInfo::new(name)` SHALL make one with both flags false and no labels. The fake SHALL answer from the specs it
stored at `ensure_network`.

#### Scenario: A missing network

- **WHEN** `inspect_network` is called for a name that has no network
- **THEN** it returns `None`, and the name still has no network afterwards

#### Scenario: An isolated network with a label

- **WHEN** a network was ensured with `internal`, `isolated` and the label `work=w1`, and `inspect_network` reads it
- **THEN** it reports `internal` and `isolated` true and the label `work=w1`

#### Scenario: A runtime written before inspect_network

- **WHEN** a host's own runtime implements every required method, and `inspect_network` is called on it
- **THEN** it compiles, and the call fails with `Unsupported`

### Requirement: A spec chooses when its image is pulled

`ContainerSpec` SHALL have `pull`, a `PullPolicy` of `IfMissing` (the default), `Never` or `Always`. It SHALL act only
when `create` makes a container; `create` of an existing container SHALL pull nothing.

#### Scenario: The default

- **WHEN** a caller makes `ContainerSpec::new("job-1", "alpine:3")`
- **THEN** its `pull` is `IfMissing`

#### Scenario: An existing container

- **WHEN** `create` is called with `Always` for a name that already has a container
- **THEN** it returns `Ok` and pulls nothing

### Requirement: A spec can set namespaced sysctls

`ContainerSpec` SHALL have `sysctls`, empty by default. Every runtime SHALL fail `create` with `InvalidSpec`, before
anything is made, for a name outside the namespaced set (`net.*`, `fs.mqueue.*`, the IPC `kernel.*` sysctls,
`kernel.domainname`), an empty name, a name with whitespace, `=` or a control character, or a value
with a control character.

#### Scenario: A bad name

- **WHEN** `create` is called with the sysctl `net.ipv4 .ip_forward=0`
- **THEN** it fails with `InvalidSpec` and makes nothing, on the fake and on Docker

#### Scenario: A sysctl outside the namespaced set

- **WHEN** `create` is called with the sysctl `vm.swappiness=10`
- **THEN** it fails with `InvalidSpec` and makes nothing, on the fake and on Docker

#### Scenario: A value with a space

- **WHEN** `create` is called with the sysctl `net.ipv4.ip_local_port_range=40000 50000`
- **THEN** it is accepted

### Requirement: A spec has ulimits

`ContainerSpec` SHALL have `ulimits`, a map from a limit's name to its soft and hard limit, empty by default.

#### Scenario: A spec without ulimits

- **WHEN** a spec is made with `ContainerSpec::new`
- **THEN** its `ulimits` are empty and the container gets the runtime's default limits

#### Scenario: No core dumps accepted

- **WHEN** a spec has the ulimit `core` soft 0 and hard 0
- **THEN** `create` accepts it

### Requirement: A spec's ulimits are checked before anything is made

`create` SHALL fail with `InvalidSpec`, making nothing, for a ulimit whose name is not one of Docker's names, whose
limit is below -1, or whose soft limit is above its hard limit, where -1 means unlimited. Docker and the fake runtime
SHALL refuse the same specs.

#### Scenario: An unknown ulimit

- **WHEN** a container is created with the ulimit `cores`
- **THEN** `create` fails with `InvalidSpec` naming it, and no container exists

#### Scenario: Soft above hard

- **WHEN** a container is created with `nofile` soft 4096 and hard 1024
- **THEN** `create` fails with `InvalidSpec`

### Requirement: A log can be followed

`follow_logs(name, cursor)` SHALL return a stream of the log lines after `cursor` (from the first line for none), each
with the cursor `logs_since` would give after it, then each new line as it is written, ending after the last line of
a container that ended or was removed, and at once for a created one. A container missing at the call SHALL fail it
with `Conflict`; an unreadable log SHALL give `Unsupported` as the first item. The default SHALL fail with
`Unsupported`.

#### Scenario: Following a running container

- **WHEN** a container wrote 3 lines, `follow_logs` is called from no cursor, and the container writes 2 more and ends
- **THEN** the stream gives the 5 lines in log order, each with its `next`, and then ends

#### Scenario: Going on from a kept cursor

- **WHEN** a follower kept the `next` of the third line, and calls `follow_logs` with it
- **THEN** the stream starts at the fourth line, and `logs_since` with the same cursor gives the same first lines

#### Scenario: A missing and a created container

- **WHEN** `follow_logs` is called for a missing container, and for a created one
- **THEN** the missing one fails with `Conflict`, and the created one's stream ends without lines

#### Scenario: A container removed during the follow

- **WHEN** a running container is removed while a host follows it
- **THEN** the stream gives the lines written before and ends

#### Scenario: A log that can never be read

- **WHEN** `follow_logs` is called for a container whose log the runtime can never read
- **THEN** the stream's first item is an `Unsupported` error, and the stream ends

#### Scenario: A runtime without it

- **WHEN** a runtime that does not implement `follow_logs` is asked to follow
- **THEN** the call fails with `Unsupported`

### Requirement: A container may name its OCI runtime

`ContainerSpec` SHALL carry an optional runtime name, checked for its form, that `DockerRuntime` passes to Docker; a
name the daemon does not know SHALL fail `create` as `InvalidSpec`.

#### Scenario: An unknown runtime

- **WHEN** a container with the runtime `cicada-no-such-runtime` is created on Docker
- **THEN** `create` fails with `InvalidSpec` and no container is left

#### Scenario: A malformed name

- **WHEN** a spec names the runtime `run sc` or `runsc.v1`
- **THEN** its check refuses it before any call to the daemon, on Docker and on the fake

### Requirement: A follow keeps ending after its end

A stream from `follow_logs` SHALL return its end again when read after it ended, on every runtime, and SHALL NOT
panic.

#### Scenario: Reading an ended follow again

- **WHEN** a host reads a follow to its end and reads it once more
- **THEN** the second read returns the end, on Docker and on the fake

### Requirement: The runtime removes one network

`ContainerRuntime::remove_network(name)` SHALL remove the network `name` when no container uses it and answer
`Removed`, answer `InUse` and keep it while a running container uses it, answer `Absent` when there is none, and
SHALL never remove a network of another name.

#### Scenario: A network in use

- **WHEN** a running container is attached to the network `n` and `remove_network("n")` is called
- **THEN** it answers `InUse` and `n` remains

#### Scenario: A free network

- **WHEN** no container uses `n`
- **THEN** `remove_network("n")` answers `Removed`, and a second call answers `Absent`

#### Scenario: A name that is a prefix of an id

- **WHEN** `remove_network` is called with the first characters of another network's id
- **THEN** it answers `Absent` and removes nothing
