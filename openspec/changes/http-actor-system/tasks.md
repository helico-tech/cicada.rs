# Tasks

Normal lane. Version: 0.29.0, set as builder.md (Version) says. Follow `design.md` and ADR 0088; the specs are
in `specs/`. Last of three grouped siblings (ADR 0083): built on `actor-system-trait` and `server-token-scopes`.

- [x] 1. **`HttpActorApi`.** The public struct of decision 1, the three routes of decision 2, `SendReceipt` as a
  re-export of the core's, the classifier of decision 3 by the response's status, no retry beyond the send's own
  (decision 5). Verify: `crates/cicada-client/tests/actor_api.rs` (on a socket over a `TestActors` node through
  `&dyn ActorApi`, and a fake router for `401`, `403`, `500`, `307`, a foreign `404`, `429`, `503`, a `400` claiming
  `503`, a closed port), every case of the design's Tests.
- [x] 2. **Portable classification.** `fixtures/status.json` gains `actorApi` (decision 4, format stays `1`, `about`
  says so) and `crates/cicada/tests/fixtures.rs` (or the client's fixture test) checks the classifier for statuses
  100–599 and the success statuses against the client and OpenAPI. Verify: `cargo test -p cicada --test fixtures` and
  the client's fixture test.
- [x] 3. **`worker --server` runs hooks and tasks.** The order of decision 6, the races of decision 7 (shared `Tasks`
  code of `node.rs`), the refusal and its help sentence gone, `docs/reference/cli.md` regenerated
  (`CICADA_UPDATE_CLI=true`); the `cicada-app` crate doc and the rustdoc of `App::on_start`/`App::task`. Verify:
  `crates/cicada-app/tests/worker_http.rs`, every case of the design's Tests, the two "stops by itself" tests
  included; the `command.rs` help test.
- [x] 4. **Sample and E2E.** The sample's start hook of decision 9 (over HTTP only); `sample-service/tests` (no
  `started-` actor on a store node, a restart's send is a duplicate); the new `SampleExecutorTest` step of the design's
  Tests, placed after the step that expects three types and no watch. Verify:
  `cargo test -p cicada-sample-service` and
  `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture`.
- [x] 5. **Changelog, handoff, ADRs.** An Added line under `## 0.29.0 — unreleased`; ADR 0042's and 0064's status lines say
  "partly superseded by 0088"; ADR 0088 stays Proposed; `docs-handoff.md` from the design's "Docs this breaks". No
  edit to `README.md`, `AGENTS.md`, `e2e/README.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [x] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-client
  -p cicada-app -p cicada-sample-service -p cicada-e2e --all-targets --all-features -- -D warnings`;
  `cargo test -p cicada-client -p cicada-app -p cicada-sample-service --all-features`;
  `cargo test -p cicada --test fixtures`; the `SampleExecutorTest` E2E class; `openspec validate http-actor-system
  --strict`; commit.
