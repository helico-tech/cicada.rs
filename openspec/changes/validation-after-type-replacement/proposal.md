# Proposal

## Why

After a type replacement an old host cannot claim that type, yet still checks creates and sends with
its local decoder. In the invoice test with a strict v1 decoder, v1 refuses the new optional field while
v2 accepts it. This matters when both serve requests during a rolling upgrade.

## What Changes

Decide which decoder a superseded host may use. Prefer treating it like a node without the type for
validation when the local and resolved hashes differ. Keep registered schema checks over HTTP and
decoder checks on a matching host. Check the effect on raw creates, typed creates and address checks.
If the current host rule stays, hand off the need to route new inputs only to upgraded nodes.

Test mixed hosts with a v2-only message and a defaulted state field. Cover repeated message ids.
Out of scope are automatic migrations, schema compatibility inference and changing claim eligibility.

## Order

After `catalog-door-section`, before `projection-life-identity`.

## Impact

Crates: cicada, cicada-axum
