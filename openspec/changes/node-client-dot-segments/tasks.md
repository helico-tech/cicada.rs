# Tasks

Normal lane. Version 0.40.2. Follow the design and spec.

- [ ] 1. Guard `ActorClient::node` with the existing segment check and document the error.
  Test the public method with both dot segments and a recording server under a prefix. Verify
  no request is sent on either error and ordinary dotted, escaped and slash-containing IDs
  keep the correct raw path before router extraction. Run the node lookup and client integration tests.
- [ ] 2. Update the version files if needed, CHANGELOG and docs-handoff.md. Mention CLI and TUI node
  detail lookups and unchanged listing and turn filters. Verify with
  `cargo fmt --all --check`, `cargo clippy -p cicada-client --all-targets --all-features -- -D warnings`,
  `cargo test -p cicada-client --all-features` with PostgreSQL,
  `CICADA_E2E=1 CICADA_E2E_ONLY=ClusterApiTest cargo test -p cicada-e2e -- --nocapture`
  for the client under Docker and `openspec validate node-client-dot-segments --strict`.
  The batch gate owns workspace checks.
