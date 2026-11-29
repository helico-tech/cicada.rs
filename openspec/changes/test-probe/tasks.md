# Tasks

Normal lane. Version: the one the change loop gives you (builder.md, Version). Follow `design.md`; the spec is
`specs/test-support/spec.md`.

- [x] 1. **The probe and its record.** `cicada_test::Probe<R: ActorRef>` with the shared record, `Received<M>`
  (`message`, `from`, `to`, `correlation_id`), one entry per message id in order of first arrival, `Probe::new()` and
  `probe.received()`, `Send + Sync`, as the design says. Verify: tests on virtual time with `TestActors`
  (`#[tokio::test(start_paused = true)]`) for "Messages from two senders", "A probe without a reply" and "A message
  handled twice"; `cargo test -p cicada-test`.
- [x] 2. **Replies.** `Probe::replying(closure)`, `ProbeReply::to_sender`, `ProbeReply::to`, `.correlation_id`; the
  error paths of decision 7 fail the turn with the cause named and keep the record. Verify: the reply scenarios of the
  spec, the three error paths included; `cargo test -p cicada-test`.
- [x] 3. **The example uses it.** The `actor-ports` example's tests use the probe where it replaces a hand-written fake.
  Verify: `cargo test -p cicada-examples`.
- [x] 4. **Changelog and docs handoff.** An Added line under the unreleased heading; `docs-handoff.md` from the
  design's "Docs this breaks", with the note that an undecodable message never reaches the probe. No edit to
  `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-test
  -p cicada-examples --all-targets --all-features -- -D warnings`; `cargo test -p cicada-test`; `cargo test -p
  cicada-examples`; `openspec validate test-probe --strict`; commit.
