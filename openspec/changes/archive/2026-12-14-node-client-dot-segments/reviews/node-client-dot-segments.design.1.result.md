Verdict: ready for tasks

No blocking findings. `NodeId::new` permits both dot IDs. `ActorClient::node` currently passes them unchanged through `percent::encode` to `Url::parse`. The existing `check_segment` rejects precisely those two raw IDs. Calling it before URL construction preserves the encoder, typed 404 handling, and query filters. Neither neighboring change conflicts.

Notes

- In the docs handoff, mention that `get node`, `describe node`, and the TUI’s node detail view also call `ActorClient::node`. Operators can still list nodes and filter running turns by these IDs.
- The recording server should inspect the raw URI path before any router nesting or path extraction. `ClusterApiTest` covers general client behavior. The existing `nodes_turns_mailbox_actions_retry_and_bulk` test covers a successful detail lookup and a missing node.

No questions for the owner.

Strict OpenSpec validation passed. I reviewed the design and existing code only. I did not run Rust or Docker tests.
