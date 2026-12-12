# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (0.37.0 once
`sandbox-network` landed; add to its section). Follow `design.md`; the specs are `specs/sandbox-door` and
`specs/agent-image`.

- [x] 1. **`--listen` takes a name.** Decision 2: resolve the host name once at start, bind every address it gives,
  exit 2 before `/ready` when it does not resolve or an address cannot be bound. Verify: the scenarios "A name of its
  own" and "A name it cannot use" in `crates/cicada-sandbox/tests/door.rs`, as the design's Tests say.
- [ ] 2. **The image target `door`.** Decision 1, in `images/agent/Dockerfile`, with the alpine base pinned by digest.
  Verify: `docker build --target door -t cicada-door:test -f images/agent/Dockerfile .` from the repository root, then
  run it with a `door.json` and a key in a mounted `/in` and `--listen 0.0.0.0:8080` published, and `GET /ready`
  answers 204; `id -u` in it is 10001.
- [ ] 3. **Changelog, handoff and finishing checks.** An `Added` entry. `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy -p cicada-sandbox --all-targets --all-features -- -D warnings`; `cargo test
  -p cicada-sandbox --all-features`; `bash scripts/ci/feature-builds.sh`; `cargo test -p cicada-examples --test docs`;
  `openspec validate sandbox-door-image --strict`. Commit.
