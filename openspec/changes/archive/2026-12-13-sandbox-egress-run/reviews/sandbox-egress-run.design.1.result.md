Verdict: not yet

Blocking
1. Design 2, `DoorRequest.egress: Vec<EgressHost>`: `DoorRequest` derives `JsonSchema`, `EgressHost` has none, and `sandbox-egress-catalog` decision 2 made `EgressEntry` the copy with a schema. Use `Vec<EgressEntry>`, converted in `DoorContainer::inputs`.
2. Design 4 sets `skipWebFetchPreflight` in every run; the sandbox-runner spec only "with any door". Pick one; add a scenario.
3. A host's own `RunPolicy` may return any `ResolvedEgress`. The run checks its LLM section (`llm.invalid`), not its hosts: a bad entry makes the door exit 2, the agent wait 5 minutes for `/ready`, the run end `failed` (`door`); the LLM upstream's host passes. Add `egress.invalid` beside `llm.invalid`, with a scenario.

Notes
1. `egress.harness` needs only the spec: put it in `RunSpec::check` after `egress.name`, so authors see it at save time (ADR 0097, part 2). Add its row to `Refusal`'s table.
2. Simpler: drop `DoorAccess.egress`; set the four variables for every run with a door. Without a profile the door answers `403`, and `refusedHosts` names what the author lacks. If kept: skip it when false (Breakage reads as if every run needs a new image), and say whether a `command` run file gets them.
3. E2E: the `claude-code` image has no `curl`; one profile cannot hold a name with and without `private` (use a second alias); a profile with a `private` entry is refused by `trifecta` unless the test catalog marks it `[exit]`.
4. `doorRead` journals `DoorRead::Read { usage: LlmUsage }`: say it gains `egress` with a serde default. `RunEnd.llm.refusals` already holds the `egress*` rules; say so.
5. Nothing shows the pinned Claude Code honours `NO_PROXY` with `HTTP_PROXY` set, or reads `skipWebFetchPreflight`; if not, every egress run's LLM calls get `egressPlainHttp`. Record it once, as `sandbox-door/recording.md` did.

Questions: none.

Not checked: build, tests; `ResolvedEgress`'s types (catalog unbuilt).
