# Tasks

Normal lane, **BREAKING** (the next minor). Follow `design.md`; the spec is `specs/topic/spec.md`. Built together with
`answer-keeps-request-headers` by one builder (ADR 0083, siblings), after it.

- [ ] 1. **The policy in `Subscribe` and the state.** `TopicMsg::Subscribe` gets `retry: Option<RetryPolicy>` (serde
  default, skipped when `None`); `TopicState` gets `retries: Vec<SubscriberRetry>` (serde default, skipped when empty);
  `TopicMsg::subscribe` and `TopicMsg::subscribe_with_retry`. A repeated `Subscribe` keeps the place and replaces the
  policy; `Unsubscribe` and a dropped subscriber remove it (decisions 1–5). Verify: unit tests for the state rules;
  `cargo test -p cicada-actors --lib topic`.
- [ ] 2. **Delivery with the policy.** `deliver` reads the subscriber's policy from the state and sets it on the send;
  the rustdoc says that a retried turn can be overtaken (decision 7). The examples and tests use the constructors
  (`examples/src/node_down.rs` included). Verify: the scenarios of `specs/topic/spec.md` with `TestActors` on virtual
  time; `cargo test -p cicada-actors --test topic`; `cargo test -p cicada-examples`.
- [ ] 3. **Contracts, changelog, handoff.** Regenerate the contract references and the sample service's snapshots
  (`CICADA_UPDATE_CONTRACTS=true cargo test --workspace`) and commit what changes; the wire format test of `Subscribe`
  with and without `retry`; a **BREAKING** CHANGELOG entry under the next minor (the contract of `cicada.topic`, the
  maintenance window, `Subscribe` literals); `docs-handoff.md` with the design's "Docs this breaks". No edit to
  `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-actors --test wire_formats`;
  `cargo test -p cicada-sample-service`; `cargo test -p cicada-examples --test docs`.
- [ ] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-actors
  -p cicada-examples -p cicada-sample-service --all-targets --all-features -- -D warnings`; `cargo test -p
  cicada-actors --all-features`; `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e` if the
  sample service's topic is used there, else say so; `openspec validate topic-delivery-retry --strict`; commit.
