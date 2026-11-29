# Tasks

Normal lane. Version: the one the change loop gives you (builder.md, Version). Follow `design.md`; the specs are
`specs/container-runtime/spec.md`, `specs/container-docker/spec.md` and `specs/container-actor/spec.md`. Run the
crate's tests with every feature: `cargo test -p cicada-containers --all-features`.

- [x] 1. **The spec field, the trait call and the fake.** `ContainerSpec` gets `secret_files: bool` (false in `new`,
  in `Debug`), with a doc that names `start_with_files`, the image's needs and the tmpfs ownership (decisions 2 and 6).
  `ContainerRuntime::start_with_files(name, files: &[CopyFile])` with its default (`start` for no files, else
  `Unsupported`) and a doc of decisions 2–4. `FakeRuntime` records the flag with the spec, checks the state first and
  then decision 4 (`InvalidSpec`, nothing started), keeps the files given at start with `FakeRuntime::secret_files`,
  logs the call with paths and lengths only, gets a `Method` for scripted failures, and makes `start` of a flagged
  container `start_with_files` with no files (decisions 3 and 8). Verify: unit tests for each scenario of
  `specs/container-runtime/spec.md`, including a hand-written runtime that keeps the default; `cargo test -p
  cicada-containers --all-features`.
- [x] 2. **The Docker backend.** In `docker/map.rs`, the pure parts of decision 5: the constant script, the wrapped
  entrypoint from the spec and the inspected image (empty lists count as not set; an empty argv is `InvalidSpec`), the
  checks of decision 4 against the inspected container's tmpfs and mounts, and the stdin bytes (header lines, contents,
  `end`). In `docker/mod.rs`: `create` with the flag sets the stdin options and the wrapped entrypoint with an empty
  command; `start_with_files` inspects the state first, checks, attaches to stdin, starts, writes and closes stdin;
  `start` of a flagged container goes through it. Contents never go into a message. Verify: map unit tests for each
  argv case (spec or image entrypoint and command, `Some(vec![])`, nothing to run), each check, and the exact bytes
  for two files; `cargo test -p cicada-containers --all-features`.
- [x] 3. **The container actor.** `Inputs` gets `secret_files: Vec<CopyFile>` (doc example as the others, no contents
  in `Debug`); `check_inputs` runs the path rule on them. With secret files, the create step sets `spec.secret_files`
  after the job's spec and starts with `start_with_files`; the poll that meets a `Created` container (`follow`) builds
  the inputs again and does the same; `InvalidSpec` or `Unsupported` from that start ends the container as refused
  (decision 7). The actor's contract does not change. Verify: tests on virtual time with `TestActors` and the fake for
  each scenario of `specs/container-actor/spec.md` and for `follow` on a `Created` container;
  `cargo test -p cicada-containers --all-features`; `cargo test -p cicada-containers --test wire_formats`.
- [x] 4. **E2E.** In `e2e/tests/suite/container_docker.rs`, the cases of the design's E2E section: the hardened
  container with two files (contents, owners, modes, the folder a tmpfs, `docker diff` without the files), `start`
  of a flagged container with no files, a file outside a tmpfs (`InvalidSpec`, still `Created`), and a tmpfs the user
  cannot write (exit 1, no command, the `cicada:` message in the logs). Label everything for the suite's sweep. Verify:
  `CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture`.
- [x] 5. **Changelog and docs handoff.** An Added line under the unreleased heading of `CHANGELOG.md`: secret files on
  a tmpfs through `secret_files` and `start_with_files`, the image's needs, `Inputs::secret_files`, and that a host's
  own runtime gets the default method. `docs-handoff.md` carries the section from the design's "Docs this breaks";
  nothing blocks. No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 6. **Finishing checks.** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets`,
  `cargo test --workspace`, `openspec validate container-secret-files --strict`, commit, then
  `python3 scripts/gate.py run --e2e` (the change touches `e2e/`).
