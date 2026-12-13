Verdict: pass

## Blocking findings

None.

## Notes

1. `crates/cicada-agents/src/run.rs:688`, with `:875`, `:884` and `:899`: the record is written in `check`. A run that ends after that and before `start` (door secret missing, pool not granted, cancelled) leaves `/cicada/run.json` in the store for good. No container retention removes it, and `RunEnd::not_started` names no `outputs`, so the host cannot find it either. Worth a later proposal: remove it on those paths, or name `outputs` in those ends.
2. `crates/cicada-agents/src/catalog.rs:221`: the new doc line is 194 columns. Rewrap it at 120.
3. `crates/cicada-agents/src/egress.rs:152`: "to the `private` and `untrusted` marks of the run that made it" reads as if the producer's marks gain the part. Clearer: "to each of those marks that the producer's record holds".
4. `run.rs:651`: the private `struct Outputs` sits next to `cicada_containers::Outputs` and the local `outputs` key. Another name would read more easily.
5. `docs-handoff.md`, "No owner": "keys its outputs so an author cannot guess them" is advice a host cannot follow. Keys are the prefix plus a random UUID. Suggest: "an author can name only outputs whose key it was given (`RunEnd.outputs`)".

Checked: all tasks are ticked and their work is in the diff. Every scenario has a test, the E2E step included. The departures are in the code and the changelog. The version is 0.37.0 everywhere it must be. Changed public structs stay `non_exhaustive`. Snapshots, ADR 0104 and its README row are updated. No protected docs are edited, and the handoff matches the code.

## Not checked

I ran no tests, clippy, fmt or E2E; I relied on the builder's report. I did not check Docker's `copy_in` of stored files, the object stores with `/cicada/run.json`, or the rebase onto the newer main.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
