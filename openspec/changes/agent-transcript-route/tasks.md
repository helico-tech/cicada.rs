# Tasks

Normal lane. Version: the batch's unreleased version (`python3 scripts/status.py`'s `release:` line names it; add to its
section). Follow `design.md`; the spec is `specs/agent-run`. Builds on `agent-transcripts`' reader
(`AgentRuns::transcript`), which must be on `main` first.

- [x] 1. **The router and its events.** Decisions 1, 3 and 4: `axum` as a dependency of `cicada-agents` (no
  feature), `AgentRuns::transcript_router(system)` with `GET /agent-runs/{R::TYPE}/{key}/transcript`, `event` items
  with `id: <seq>`, `?from=` and `Last-Event-ID`, `end`, `failed` for the reader's error, the keep-alive comment every
  15 s with `Cache-Control: no-cache` and `X-Accel-Buffering: no`, the interval copied when built. Rustdoc with
  decision 2's auth rule (no auth of its own; a cookie or `fetch`; loopback is no protection) and "call `archiver`
  first". Verify: "A late viewer", "Resuming", "A running run", "A reader error", "A client that goes away", with the
  router called in-process on the fake runtime and virtual time.
- [x] 2. **The answers before the stream.** The key decoded once as on `/actors/{type}/{key}`; a key that does not
  decode, a refused key and an absent run are `404` `not-found`; a bad `from` or `Last-Event-ID` is `400`
  `bad-request`, both as the core's `Problem` in `application/problem+json`; the lookup's store error is `200` with
  one `failed` event. Verify: "An absent run", "The lookup fails", "Bad numbers", "A key the run type refuses", "An
  encoded key".
- [ ] 3. **Changelog, handoff and finishing checks.** An `Added` entry. `docs-handoff.md` as the design's Breakage
  says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo test -p cicada-agents --all-features`; `cargo test --workspace`; `cargo test -p cicada-examples --test docs`
  and `--test skill`; `cargo deny check advisories` if `Cargo.lock` changed; `openspec validate agent-transcript-route
  --strict`. Commit.
