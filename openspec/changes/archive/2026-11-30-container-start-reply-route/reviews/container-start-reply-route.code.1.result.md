Verdict: pass

## Blocking findings

None.

## Notes

1. `crates/cicada-containers/src/actor/mod.rs:523-525`: the `ContainerActor` rustdoc on correlation lists the arming
   messages as "the `Start`, or a later `Stop`, `Remove`, `Check` or `Start`". It should name `StartWithReply` too, since
   the reply follows the same rule (the correlation test proves it).
2. Handoff section 6, caveat: "0.28 ignores the `reply` field" is true of the decoder (no `deny_unknown_fields`).
   But a 0.28 node already refuses the type, because the registered contract hash differs. The docs session could say
   it that way.
3. Process: the version is 0.29.0 and the design says it ships "after 0.28.1 is released". No `v0.28.1` tag exists
   locally, and `origin/main` is behind local `main`. The loop should release 0.28.1 before this lands, or this commit
   becomes part of the 0.28.1 tag's tree.
4. `delivered()` is a small internal split of `deliver`, shared with `answer`. It is fine and stays within the design.

## Checked

- All 5 tasks are ticked, and their work is in the diff.
- Every spec scenario has a test: the flow test (`test.caller`), the collection, the stop first, the late request,
  one caller, a route after a target, an unregistered type, correlation, and the wire tests for both fields, a 0.28
  state and the message sample.
- Handler logic: every refusal returns before any state change. A route is saved only when none is saved. A late
  route sends without a poll. Progress depends only on `target`, so a route never sets `CICADA_PROGRESS_FILE`. A store
  error fails the turn, and other refusals are saved as `undelivered`.
- The contract fixture is regenerated. The CHANGELOG has the BREAKING entry. The version is 0.29.0 in `Cargo.toml`,
  `Cargo.lock`, both skills, `plugin.json` and `openapi.json`.
- ADR 0085 was already on `main` with its row.
- No protected docs are edited. The handoff matches the code at head.
- `cicada-actors`'s normal dependencies are light: no TLS, and no `cicada-containers`.

## Not checked

- I ran no tests and no `dependency-trees.sh`. I relied on the builder's report.
- I did not compile the handoff's proposed guide block.
- No E2E.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
