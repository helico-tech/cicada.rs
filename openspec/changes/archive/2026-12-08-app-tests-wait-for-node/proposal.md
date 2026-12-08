# Proposal

## Why

Two tests in `crates/cicada-app/tests/app.rs` fail now and then under load:
`node_config_for_sees_the_selected_types_in_host_order_and_flags_win` (`nodes.len()` was 0, not 1) and
`the_last_node_config_builder_call_wins` (index 0 of an empty node list). Each passed alone. Both builders of the 0.32.0
batch saw one of them fail once (2026-12-08). Both read `ActorClient::nodes()` right after `Running::serve` returns:
the HTTP server is up, but the node may not have written its row yet. A batch gate can fail on it.

## What Changes

- Both tests wait for the node's row with the existing `eventually` helper of `tests/common` before they check it.
- Any other test in the file that reads `nodes()` right after a start does the same.

## Out of scope

- Changing when `serve` starts listening or writes its node row.

## Lane

Lane: fast

## Order

After `member-probe-timeout`. Before `app-command-aliases`.

## Impact

Crates: cicada-app.

Tests only.
