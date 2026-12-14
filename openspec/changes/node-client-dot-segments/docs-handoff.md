# Docs handoff for node-client-dot-segments

Version: 0.40.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`ActorClient::node` returns `ClientError::Invalid` for a node ID equal to `.` or `..` before sending a request.
In `crates/cicada-client/tests/client.rs`, `node_lookup_keeps_the_id_in_one_path_segment` records every request.
It sees none for those IDs and sees `/api/nodes/n.2%2Fa` and `/api/nodes/%252E` for `n.2/a` and `%2E`.

## 1. Looking up a node

**Where.** `docs/guide/http.md`, `The client`, after the paragraph on client errors.

**Text.** Choose a node ID other than `.` or `..` if you want to inspect the node over HTTP. URL parsing removes
those path segments, so `ActorClient::node` returns `ClientError::Invalid` without sending a request. The CLI
commands `get node` and `describe node` and the TUI's node details use this lookup.

**Caveats.** Both IDs remain valid in the store and appear in `get nodes`. You can still filter turns with
`get turns --node` for either ID. Dots within a longer name work as before.

## Blocking

None.

## Status

The HTTP guide text is proposed for the docs session. No protected files changed.
Formatting, strict Clippy for `cicada-client`, and strict OpenSpec validation passed. All 107 client tests
passed with PostgreSQL configured, including the 45 client integration tests. All 11 Docker scenarios in
`ClusterApiTest` passed.
