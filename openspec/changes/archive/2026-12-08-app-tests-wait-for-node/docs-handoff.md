# Docs handoff for app-tests-wait-for-node

Version: none. This change is not released: it changes tests only.

## What changed

None. Three tests in `crates/cicada-app/tests/app.rs` now wait for the node rows before they read them, through a
small helper `listed_nodes` built on `eventually`: `node_config_for_sees_the_selected_types_in_host_order_and_flags_win`,
`the_last_node_config_builder_call_wins` and `a_worker_handles_what_a_serving_node_that_hosts_nothing_accepts`.
`serve` prints its address before its node has written its row, so a read right after the start could see no row.
Users see nothing new: no public item, behaviour, command line or guide changes.

## Blocking

None.

## Status

`cargo test -p cicada-app --test app` passed 20 runs of 20 with the machine under load (24 `yes` processes on 18
cores, and another builder's `cargo test` beside it; load average about 22). The old test file failed 3 runs of 20
under the same load, at the two named tests. No prose is needed.
