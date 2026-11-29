# Docs handoff for container-secret-files

Version: 0.27.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `ContainerSpec::secret_files: bool` (false by default, shown in `Debug`) makes a container wait for secret files.
- `ContainerRuntime::start_with_files(name, files: &[CopyFile])` starts the created container and writes `files` onto
  a tmpfs of it before its command runs. The files are owned by the container's user, have their `mode`, never land
  on the runtime's disk and are gone with the container. For a container made with `secret_files`, `start` is this
  call with no files: the command runs without any.
  - State first: a running, exited or failed container is `Ok`, gets no files and none is checked. Missing is
    `Conflict`.
  - `InvalidSpec`, nothing started, for files on a container made without `secret_files`, and for a file that breaks a
    rule: the path rule of `copy_in`; no control character and no trailing space in its path; its folder is the target
    of a tmpfs of the container with no volume or bind mount at or below it (so `/run/secrets/key` for a tmpfs at
    `/run/secrets`, not `/run/secrets/sub/key`); a mode of at most `0o777`; at most 16 files, each at most 64 KiB, with
    distinct paths. No message names contents.
  - The trait's default calls `start` when `files` is empty and fails with `Unsupported` otherwise, so a host's own
    runtime compiles unchanged.
- Docker: with `secret_files`, `create` opens stdin once and makes the entrypoint `/bin/sh -c <fixed script>
  cicada-secret-files <argv>`, where `<argv>` is what Docker would run: the spec's entrypoint or the image's, then the
  spec's command, or the image's only when the spec sets no entrypoint (an empty list counts as not set). Nothing to
  run fails `create` with `InvalidSpec`. `start_with_files` attaches to stdin, starts the container and writes each
  file's mode, length and path, its bytes, and `end`. The script writes the files, then `exec`s the command, whose
  stdin is then at its end. If stdin ends before `end` (the host died between start and write) or a file cannot be
  written, the container exits 1 with a message starting `cicada:` on stderr, before its command runs.
- The container actor: `Inputs::secret_files: Vec<CopyFile>`, built at each create with the other inputs and never
  stored. With any, the actor sets `secret_files` on the job's spec and starts with `start_with_files`; a later poll
  that finds the container still `Created` builds the inputs again and starts it the same way. `InvalidSpec` or
  `Unsupported` from that start ends the container `failed` as `notStarted`. The actor's contract does not change.
- `FakeRuntime`: `secret_files(name)` reads the files given at start back; `Call::StartWithFiles { name, files }` lists
  paths and lengths only; `Method::StartWithFiles` scripts failures.

Proof: the fake's unit tests in `crates/cicada-containers/src/fake.rs` (`start_with_files_runs_the_container_with_its_files_on_a_tmpfs`,
`start_of_a_container_with_secret_files_runs_it_without_any`, `a_started_container_gets_no_secret_files_and_none_is_checked`,
`a_refused_secret_file_starts_nothing`, `the_call_log_names_paths_and_lengths_only`,
`a_runtime_without_start_with_files_refuses_files_and_starts_without`); the shared checks in `src/paths.rs`; the
wrapper, argv and stdin bytes in `src/docker/map.rs`; the actor in `crates/cicada-containers/tests/actor.rs`
(`secret_files_are_given_at_the_start_and_never_stored`, `a_secret_file_the_runtime_refuses_ends_failed_without_retries`,
`a_runtime_without_start_with_files_ends_failed_at_once`, `a_created_container_being_followed_is_started_with_its_secret_files`);
and E2E in `e2e/tests/suite/container_docker.rs` (`secret_files_reach_a_tmpfs_of_a_hardened_container`,
`start_of_a_container_with_secret_files_runs_it_without_any`, `a_refused_secret_file_leaves_the_container_created`,
`a_tmpfs_the_user_cannot_write_exits_1_before_the_command`, `a_broken_stream_exits_1_before_the_command`).

## 1. Secret files

**Where.** `docs/guide/containers.md`, a new section `Secret files` under `Runtime calls`, after `Copy files in` (or
after `Make folders`).

**Text.** A hardened container (`read_only_root`, a tmpfs) can get a few small secrets, such as an API key or a Git
token, that never land on the Docker machine's disk. Make the container with `spec.secret_files = true` and a tmpfs
where the files go, writable by the container's user (its `uid`/`gid`, or a `mode`), then start it with
`start_with_files(name, &files)` instead of `start`. Each file goes directly into the folder of a tmpfs, at most 16 files
of at most 64 KiB, mode at most `0o777`; the files are owned by the container's user and are gone with the container.
`start` of such a container runs it with no files. A started container gets no files, so a repeat is safe.
Why not `copy_in`: it writes before start, and a tmpfs is mounted at start over what was written; a copy into a running
container with a read-only root fails, and with a writable root it lands in the container's layer on disk.
How Docker does it: the entrypoint becomes a fixed `/bin/sh` script that reads the files from the container's stdin,
writes them, then runs the real command (the spec's or the image's) in its place. The image needs `/bin/sh`, `dd` and
`chmod` (busybox or coreutils). An image without `/bin/sh` (distroless) fails the start with `InvalidSpec`; one
without `dd` or `chmod` exits 1 with a `cicada:` message in its logs. The command keeps the image's umask. The contents travel only over Docker's attach
stream: never in the config, the command line, the logs or a layer. A Rust block can follow the E2E test
`secret_files_reach_a_tmpfs_of_a_hardened_container` (a tmpfs at `/run/secrets` with `uid = Some(1000)`,
`mode = Some(0o700)`, `user = Some("1000:1000")`, two files of modes `0o400` and `0o440`); no file of `examples/` has it.
For the container actor, put them in `Inputs::secret_files` (see item 2).

**Caveats.** If the stream breaks (the host dies between start and write) or a file cannot be written, the container
exits 1 before its command runs, with a `cicada:` message on stderr. The actor sees that as the command's own exit 1;
the logs tell them apart. The command's stdin is at its end, not a terminal or a pipe it can read. Rotating a secret in
a running container and secret stores are not covered.

## 2. The actor's secret files

**Where.** `docs/guide/containers.md`, `The container actor`, `Define a job`, near the inputs (`ContainerJob::inputs`).

**Text.** `Inputs::secret_files` holds files for a tmpfs of the job's spec. With any, the actor sets `secret_files` on the
spec and starts the container with `start_with_files`; like the other inputs they are built at each create and never
stored, and a poll that finds the container still `Created` builds them again, so it never runs without them. A file
the runtime refuses (such as one outside every tmpfs) or a runtime without `start_with_files` ends the container
`failed` as `notStarted` at once. The existing advice "put secret files on the container's own file system, not on a
volume" now holds for `files`; for a hardened container use `secret_files`.

## 3. Write or wrap a runtime

**Where.** `docs/guide/containers.md`, `Write or wrap a runtime`.

**Text.** Add `start_with_files` to the calls with a default: it calls `start` without files and fails with
`Unsupported` with any, and the container actor then ends a container that has secret files `notStarted`. Add it to the
calls a wrapper of `DockerRuntime` must forward (with `info`, `logs_since`, `copy_out` and `make_dirs`).

## 4. Test with the fake

**Where.** `docs/guide/containers.md`, `Test with the fake`, the table.

**Text.** A row: `secret_files(name)` | The secret files `start_with_files` gave the container. `calls()` shows
`StartWithFiles` with paths and lengths only.

## Blocking

None.

## Status

`cargo test -p cicada-containers --all-features`, the container E2E class (37 passed, 5 new) and the finishing checks
of task 6 ran; see the report. All prose above is proposed text; nothing of `docs/` is written.
