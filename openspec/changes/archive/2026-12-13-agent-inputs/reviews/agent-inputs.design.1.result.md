Verdict: not yet

Blocking
B1. design 2/5: the `owner` step breaks running runs. Replay is positional (`flow.rs` `replay`): every v1 run past `check` fails on upgrade, against ADR 0100. A failed owner write has no error path. Fix: write inside the `check` closure once resolved; a store error gives `inputUnavailable`.
B2. Trifecta: `sandbox-door-egress`, earlier, marks input kinds; stored inputs have none. One author splits a refused run: A (private mount, untrusted input) writes `/out`, B reads it with egress. The owner rule cannot stop this (Q1).
B3. ADR 0097's non-goal: "runs have no owner, anyone … may use its outputs". ADR 0104 names neither the departure nor the threat.
B4. Order: `input.size` needs the policy's `inputBytes`, so it cannot come "before the policy". A host policy's `Resolved::stored_inputs`, if trusted, bypasses the owner rule. Fix: spec check, reads, policy, then the run fills the inputs (in `ContainerRequest`), then `input.size`.
B5. `outputs` is unchecked: a bad key gives the store's `Invalid`, which becomes the retryable `inputUnavailable`. Refuse it in the spec check (`check_container_name`, and the runs' prefix, so a host job that copies out `/` cannot forge the owner file).

Notes
1. Cap the stored inputs: each key costs a read and a listing.
2. `copy_in` writes uid 0 with the agent's mode, setuid kept. Use 0o644: only agent containers set `no_new_privileges`.
3. Read before `create`; compare each size with the checked one.
4. `sandbox-changes` raises `AGENTS_VERSION` first: "by one", not "to 2".
5. No scenarios: `input.missing`, `limits.input`, a key without the owner file.

Questions
Q1. A stored input's marks: the producing run's, saved with the author (my pick), or one catalog mark?
Q2. A document from elsewhere: is the owner file a format hosts write?

Not checked: catalog code, E2E, the fake copy.
