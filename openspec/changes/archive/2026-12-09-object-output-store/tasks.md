# Tasks

Version: the unreleased one `python3 scripts/status.py` names (0.33.2 if 0.33.1 is out). Follow `design.md` and ADR
0095.

- [x] 1. **Feature, type and keys** (design: Feature and dependencies, Layout, Decisions). The workspace dependency
  `object_store = "0.14.2"`, the feature `objects` of `cicada-containers` and its re-export of `object_store`, the
  dev-dependency turning `objects` on, `objects` in the `cicada-containers` features of `examples/Cargo.toml`, and
  `scripts/ci/feature-builds.sh` and `dependency-trees.sh`. `ObjectOutputStore` with its prefix, the keys (`safe_name`
  moved to `outputs/mod.rs` for both stores), the generation object and the error mapping by cause, with rustdoc on
  every public item. Tests: the error mapping (`TimedOut` is `Unavailable`, `PermissionDenied` and no `io::Error` are
  `Other`, `NotImplemented` named by call, no message with a path) and a layout test that pins the keys of a small
  state. Verify: `cargo check -p cicada-containers --features objects`; `cargo test -p cicada-containers --features
  objects,testing --lib outputs`; `python3 -m unittest discover -s scripts -p 'test_*.py'`.
- [x] 2. **The log** (`log_end`, `append_logs`, `read_logs`; design: Methods, Crash and race cases). The page created
  only if absent, the call id, the re-read of the generation after the write and the restart limit of 3. Tests: 8
  appends after one cursor on a multi-thread runtime (one `Ok`, lines stored once); two first writers; a retried write
  that landed gives `Ok` and a racer's page `Conflict`; `Some(after)` with no generation gives `Conflict` and writes
  nothing; a `remove` between `Create` and the re-read; a generation that keeps changing gives `Unavailable`; a page
  gone between `AlreadyExists` and its GET restarts; a gap ends `read_logs`. Verify: `cargo test -p cicada-containers
  --features objects,testing --lib outputs::objects`.
- [x] 3. **The files** (`put_file`, `files`, `read_file`). The header of path and mode, its reads stopping at the
  object's size. Tests: `Job` and `job`, `/out/A` and `/out/a` apart on `LocalFileSystem` in a temp folder, which the
  test first checks for case-insensitivity and reports; a path of 5000 bytes and one full of `"` and `\` listed by
  `files`; the mode kept. Verify: as task 2.
- [x] 4. **`remove` and its cleanup.** Deleting the generation first, then everything outside the current one. Tests:
  objects of a dead generation are ignored and deleted by the next `remove`; an empty block folder and a staged `#1`
  file on disk are skipped; a crash after the generation's delete leaves a fresh container. Verify: as task 2.
- [x] 5. **Conformance, cost, changelog and handoff.** `check_output_store` on `InMemory` (twice, under a prefix,
  beside other data) and on `LocalFileSystem::new_with_prefix` in a temp folder, with and without fsync and automatic
  cleanup; a counting wrapper asserts the request counts of the design's table, and none for invalid input. An Added
  entry under the unreleased version in `CHANGELOG.md` (see builder.md, Version), naming ADR 0095 and the tests.
  `docs-handoff.md` for the docs session as the design's Docs section lists it (the guide's new section and its
  doctest, the intro of "Keep outputs", no `expire`, the bucket lifecycle warning, `docs/architecture.md`, the
  `AGENTS.md` map). Verify: `cargo test -p cicada-containers --features objects,testing`; `cargo test -p
  cicada-examples --test docs`.
- [x] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-containers
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-containers --all-features`; `cargo check -p
  cicada-containers` with each of `testing`, `docker` and `objects` alone and with none; `cargo test -p
  cicada-examples --doc` and `--test docs`; `cargo deny check advisories`; `python3 -m unittest discover -s scripts -p
  'test_*.py'`; `openspec validate object-output-store --strict`; commit. E2E: no class is affected (no `serve`,
  `worker` or HTTP crate changes); the batch gate runs the suite.
