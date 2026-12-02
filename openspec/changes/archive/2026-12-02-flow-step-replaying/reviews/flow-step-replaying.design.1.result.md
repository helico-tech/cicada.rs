Verdict: not yet

## Blocking

1. **The spec's definition does not match Decision 1.** `specs/flows/spec.md`, requirement text: "true while the execution has saved journal entries ahead of it, or after its first new entry or misuse". The proposal says the same. But in `flow.rs` the latch is also set when nothing new is saved and nothing is misused: an early sleep (`Latch::Waiting`), a parked open wait (`Parked`), a wait's decision (`Close`) and a closure's error (`Failed`). After an early sleep that is the last entry, `cursor == journal.len()`, so the spec says false while `latch.is_some()` returns true. Fix: say "or after a helper of this execution suspended it (a new entry, a sleep or wait that is not over, a wait's decision, a closure's error or a misuse)". Add a scenario for an early sleep, or widen "After a new entry" to cover it.

## Notes

1. Rustdoc and handoff: the rule covers effects, but not control flow. A `Step` helper called under `!replaying()`, or a branch that reaches one, breaks replay on the next turn: a permanent mismatch, or "unconsumed saved entries", and the run is stuck. This is the first API whose value changes between executions at the same point. Say so next to the at-least-once rule.
2. Tests: a public (unarmed) `Continue` runs no flow code (`flow.rs` ~2585, it only re-arms). To exercise "an early Continue during the sleep", deliver the armed `Continue` early (deliver-now). Write the scenario so the builder does not test a no-op.
3. Guide line "Code outside steps must be deterministic and free of external effects" now needs a qualifier for log lines. The handoff covers this; name that line in it.
4. Checked and fine: one behaviour, about 3 tasks. No clash with `log-filter-caps-bollard` (cicada-app only). No guarantee weakened. Reply and `Cancel` turns run no flow code, so the "first reached" reasoning holds. `Cleanup` gets it through `Deref`.

## Questions for the owner

None.

## Not checked

The cleanup's lookup paths in depth. The flow integration tests in `crates/cicada-actors/tests/flow.rs`. Whether the `log` crate or the span setup changes anything.
