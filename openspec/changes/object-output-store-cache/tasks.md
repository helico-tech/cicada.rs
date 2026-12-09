# Tasks

Siblings grouped by ADR 0083: these tasks build `object-output-store-cache` and `object-output-store-expire`; both
are archived together. Version: the unreleased one `python3 scripts/status.py` names (0.33.3 if 0.33.2 is out).
Follow `design.md`, ADR 0095 and ADR 0096.

- [x] 1. **The cache and the warm append** (design: Decisions on the cache). The per-container entry in the store,
  shared by clones, written only after a read of `gen`; its bound of 1024 with least-recently-used eviction and its
  drop rules; the warm `append_logs` that keeps the first read of `gen` and creates the remembered next page, with the
  call-id check and the second read of `gen` as today. Tests in `outputs/objects/tests.rs`: the request table warm and
  cold (two more new values pin the cold 4 and 6); two values on one `InMemory` as two nodes; a remove by the other
  value; the overlap test with a warm value; the bound; `a_page_gone_between_list_and_get_restarts_the_call` on a new
  value. Verify: `cargo test -p cicada-containers --features objects,testing --lib outputs::objects`.
- [x] 2. **The warm `log_end`** (read `gen`, `head` on the remembered next page, list only when it exists), and the
  archiver tests in `objects/tests.rs` with paused time: an idle round over a warm value costs 2 requests and no list,
  a round with new lines 5, a cold round with one page 7; two archivers with two values store every line once.
  Verify: as task 1.
- [x] 3. **`expire`** (Decisions on expire): `with_retention_days` and `expire()` on `ObjectOutputStore`, the newest
  `last_modified` of a container's objects from one list of `<prefix>/containers/`, a second look at the container
  just before removing it by today's `remove` path, an empty second look not counted, errors that name the safe name
  and the cause only; `is_safe_name` moved as the design says; the before hook added to `Wrapped::list`. The expire
  tests of the design (31 and 29 days with 30, a log with an old and a new page, dead objects only, other objects that
  stay, no retention, a write before the second look, a failed delete, the expiring value's entry, request counts, no
  key, prefix or path in a message). Verify: as task 1.
- [x] 4. **Rustdoc, changelog and handoff.** The rustdoc of `ObjectOutputStore`: the cache per value (give one value
  per node), the new request table, the two facts the cache's safety rests on, `expire` and its race with a writer
  on another node. An Added entry under the unreleased version in `CHANGELOG.md` (see builder.md, Version).
  `docs-handoff.md` as the design's Docs handoff section lists it (the guide's Requests and Expire bullets, Retention,
  an upgrade section saying that 0.33.2 and newer nodes can share a prefix, the architecture row). Verify: `cargo
  test -p cicada-examples --test docs`.
- [x] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-containers
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-containers --all-features`; `cargo check -p
  cicada-containers` with each of `testing`, `docker`, `objects`, `objects-aws` and `objects-azure` alone and with
  none; `cargo test --workspace`; `cargo test -p cicada-examples --doc` and `--test docs`; `openspec validate
  object-output-store-cache --strict`; commit. E2E: no class changes; `ObjectStoreDockerTest` must pass unchanged in
  the batch gate.
