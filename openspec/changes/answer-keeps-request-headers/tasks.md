# Tasks

Normal lane, **BREAKING** (the next minor). Follow `design.md`; the specs are `specs/permit-pool/spec.md`,
`specs/placement-pool/spec.md` and `specs/job-graph/spec.md`. Built together with `topic-delivery-retry` by one
builder (ADR 0083, siblings).

- [x] 1. **The stored headers.** A shared helper in `cicada-actors` that takes a message's headers and returns those to
  keep: trace context left out (`traceparent`, `tracestate`, `baggage`, `cicada-link-*`), name order, at most 1,024
  UTF-8 bytes of names and values, a skipped header logged at `warn` by name only (decision 2), and a check used by
  the actors' `check()`. Verify: unit tests for the exclusions, the bound (a big header skipped, a smaller later one
  kept) and the check; `cargo test -p cicada-actors --lib`.
- [x] 2. **Permit pool.** `WaitingRequest` and `PermitHolder` get `headers` and `correlation_id` (serde default, skipped
  when empty), filled from the `Acquire`, kept by a repeated `Acquire`, carried to the holder, and set on the `Notify`
  self-send of each notice; `check()` refuses bad stored headers. Verify: the scenarios of `specs/permit-pool/spec.md`
  with `TestActors` on virtual time and `CopyHeaders::new(["work-id"])`; `cargo test -p cicada-actors --test permits`.
- [x] 3. **Placement pool.** The same for `PlacementAsk` and `PlacementHolder`, on `Notify` and `TellGone` (whose holder
  is removed before it runs: the headers go on the self-send). Verify: the scenarios of `specs/placement-pool/spec.md`;
  `cargo test -p cicada-actors --test placement` (or the placement tests where they live).
- [x] 4. **Job graph.** `JobGraphState` gets the two fields, filled by a `Start` while both are empty, set on the
  `Dispatch`, `SendCancel` and `Report` self-sends, and directly on a `JobGraphEnd` sent in an outside `Report`'s turn.
  The `CopyHeaders` doc in `crates/cicada/src/observer.rs` names which actors keep the request's headers (decision 4).
  Verify: the scenarios of `specs/job-graph/spec.md`; `cargo test -p cicada-actors --test job_graph`.
- [ ] 5. **Contracts, changelog, handoff.** Regenerate the contract references (`CICADA_UPDATE_CONTRACTS=true cargo
  test --workspace`) and commit what changes; a **BREAKING** CHANGELOG entry under the next minor (contracts of
  `cicada.permits`, `cicada.placement`, `cicada.job-graph`; struct literals of the five structs; the maintenance
  window); `docs-handoff.md` with the design's "Docs this breaks". No edit to `README.md`, `AGENTS.md` or the
  handwritten docs. Verify: `cargo test -p cicada-actors --test wire_formats`; `cargo test -p cicada-examples --test docs`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-actors
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada --all-features`; `cargo test -p cicada-actors
  --all-features`; `openspec validate answer-keeps-request-headers --strict`; commit.
