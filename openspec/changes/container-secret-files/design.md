# Design

Factory runs hardened containers (`read_only_root`, a tmpfs) and must hand each one or two secret files that never
land on the Docker machine's disk. I checked Docker 29.4 (API 1.54) on 2026-11-29:

- Docker's archive copy (`copy_in`, `docker cp`) onto a tmpfs of a **running** container with a read-only root fails
  ("container rootfs is marked read-only"). With a writable root it writes the file into the container's layer on
  disk, hidden under the tmpfs.
- Before start the tmpfs is not mounted, so a copy lands in the layer, on disk.
- A local volume of type `tmpfs` loses its contents when Docker unmounts it after the copy, so the file is gone at
  start.
- What works: the container's own process writes the file. Its entrypoint reads the bytes from stdin onto the tmpfs,
  then `exec`s the real command. Tested on `alpine:3` (busybox) and `debian:bookworm-slim` (coreutils), with
  `--read-only`, `--init`, a tmpfs owned by uid 1000 and `--user 1000:1000`. The files are owned by the container's
  user, have their mode, and the command gets stdin at its end.

The owner's standing autonomy for Factory's line (A1) covers these picks.

## Decisions

1. **Stdin into a wrapped entrypoint.** The bytes travel only over Docker's attach stream to the process, which
   writes them onto the tmpfs. They never appear in the container's config, its command line, its logs or a layer.
   Not taken: `docker exec` after start (the command already runs, so it would need a wait), secret environment
   written to files (the values sit in the container's config on disk, `config.v2.json`), and the copies above.
2. **The shape: a flag at create, the files at start.** `ContainerSpec::secret_files: bool` (default false) makes the
   container wait for its secret files. `ContainerRuntime::start_with_files(name, files: &[CopyFile])` starts it and
   writes the files; `CopyFile` already keeps contents out of `Debug`. The trait's default implementation calls `start`
   when `files` is empty and fails with `Unsupported` otherwise, so another runtime still compiles. Contents never
   sit in a spec, so a spec can be stored or logged. Not taken: paths declared in the spec and matched at start. It
   needs the runtime to keep the list on the container, and gives a second place to get wrong.
3. **`start` and `start_with_files` on one container.** For a container made with `secret_files`, `start` is
   `start_with_files(name, &[])`: the command runs with no files. `start_with_files` with files on a container made
   without the flag fails with `InvalidSpec`, writing nothing. The state is checked first: a running, exited or
   failed container is `Ok` and gets no files, without the checks of decision 4, as for `start`; a container runs at
   most once.
4. **Where a file may go, checked before start** (`InvalidSpec`, nothing started):
   - the shared path rule, and no control character or trailing space (the script's `read` would cut them);
   - the file's folder is the target of a tmpfs of the container, with no volume or bind mount at or below it;
   - a mode of at most `0o777`;
   - at most 16 files, each at most 64 KiB, with distinct paths.

   The fake checks against its stored spec. Docker checks against the inspected container's tmpfs and mounts.
5. **Docker: the wrapper.** With `secret_files`, `create` sets `OpenStdin`, `StdinOnce` and `AttachStdin`. The
   entrypoint becomes `["/bin/sh", "-c", SCRIPT, "cicada-secret-files", <argv>...]` with an empty command. `<argv>`
   is what Docker would run: the spec's entrypoint, or the image's from an image inspect; then the spec's command, or
   the image's only when the spec sets no entrypoint. As in Docker, an empty list counts as not set (`Some(vec![])` is `None`). An empty
   `<argv>` fails with `InvalidSpec`. `SCRIPT` is a
   constant, so nothing from a caller is put into shell code:

   ```sh
   umask 077
   fail() { echo "cicada: $1" >&2; exit 1; }
   while read -r mode len path; do
     if [ "$mode" = end ]; then exec "$@"; fi
     dd of="$path" bs=1 count="$len" 2>/dev/null || fail "cannot write the secret file $path"
     chmod "$mode" "$path" || fail "cannot set the mode of the secret file $path"
   done
   fail "the secret files did not arrive"
   ```

   `start_with_files` attaches to stdin, starts the container, and writes for each file `<mode in octal> <len> <path>\n`
   followed by its bytes, then `end\n`. Then it closes stdin. A path with a newline or a trailing space fails decision 4.
   `dd bs=1` reads exactly `len` bytes, and `read` reads byte by byte, so nothing is read ahead. If the stream breaks,
   `read` gets the end of stdin before `end`, and the container exits 1 with that message before its command runs. `dd` hides only its own
   record counts; a failed write (a tmpfs the user cannot write, no `dd`) still prints a message and exits 1 (design
   review 1).
   This covers a host that dies between start and write: `StdinOnce` closes stdin when it detaches. The pure parts
   (argv, header lines, checks) go in `docker/map.rs`.
6. **The image needs `/bin/sh`, `dd` and `chmod`.** Busybox and coreutils both work. An image without them (such as
   distroless) fails at start, and the container's exit and stderr say so. Docs say this. The tmpfs must be writable
   by the container's user (its `uid`/`gid` or `mode`). The files are owned by that user.
7. **The container actor.** `Inputs` gains `secret_files: Vec<CopyFile>`, built at each create like the rest and never
   stored, so the contract of the actor does not change. When it is not empty, the actor sets `spec.secret_files`
   after the job's spec, and starts with `start_with_files`. Otherwise it calls `start`, as today. `check_inputs` runs
   the path rule on them too. An `InvalidSpec` from the start already ends the container as refused (`start_failed`).
   A replayed step that finds the container `Created` creates (keeps) it and starts it with the files again. The
   poll's step that meets a `Created` container (`follow`, which calls `start` today) builds the inputs again too, and
   starts with `start_with_files` when there are secret files, so a container never runs without them. An
   `Unsupported` from `start_with_files` (a host's runtime with the default method) also ends the container as
   refused, as `make_dirs` does (design review 1).
8. **The fake** records `secret_files` with the spec, checks decision 4, and keeps the files given at start. A test can
   read them back (`FakeRuntime::secret_files(name)`), and the call log shows `start_with_files` with paths and lengths
   only.
9. **No ADR, no wire change.** ADR 0056 already allows new runtime options. The contract of the container actor is
   unchanged.

## E2E

`e2e/tests/suite/container_docker.rs`, on alpine:
- A container with `read_only_root`, a tmpfs at `/run/secrets` (uid 1000, mode 0700), user `1000:1000` and two files
  (modes 0400 and 0440). Its command prints the files' contents, owners and modes; the logs show them. The command
  checks with `grep /run/secrets /proc/mounts` that the folder is a tmpfs. `docker diff` lists no file below
  `/run/secrets`.
- `start` of a container made with `secret_files` runs its command with no files.
- A file outside a tmpfs fails with `InvalidSpec`, and the container stays `Created`.
- A tmpfs the container's user cannot write: the container exits 1, its command does not run, and its logs carry the
  `cicada:` message.

Known limit: the wrapper's exit 1 looks like the command's own exit 1 to the actor; the logs tell them apart.

## Docs this breaks

None: no doctest builds these. The docs handoff asks for a "Secret files" section in `docs/guide/containers.md`.
It covers the flag, `start_with_files`, `Inputs::secret_files`, the image's needs (decision 6), tmpfs ownership,
and why `copy_in` cannot do this; and `start_with_files` in both lists of
"Write or wrap a runtime" (the calls with a default, and the calls a wrapper must forward). CHANGELOG: an Added line, noting that a host's own runtime gets the default method.
