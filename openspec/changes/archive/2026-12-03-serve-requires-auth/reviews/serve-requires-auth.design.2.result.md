Verdict: not yet

## Blocking

1. **The sample opts out by itself** (design.md, Decision 8: "passes `--no-auth` when it has neither"). This goes against "running without it is an explicit opt-out" (proposal Why, ADR 0090). It brings back the open `0.0.0.0:8080` default of the image. E2E sets `CICADA_NO_AUTH=true` anyway, so it is not needed. It is also not specified: `run_process` calls `run_async`, which reads argv, and `worker` refuses the flag. Fix: drop it. The image then refuses to start unless `API_TOKEN`, `SAMPLE_TOKENS` or `CICADA_NO_AUTH` is set. The sample tests pass `--no-auth`.
2. **A left-over `CICADA_TOKENS_FILE` is ignored without a word** (spec, "A missing file"). On a host that calls `App::host_auth()`, the operator loses the scope checks with no sign. Fix: when it is non-blank, `serve` fails with exit code 2 and the error names `App::tokens`. The sample's `refuse_old_variables` already does this for old variables.
3. **Error paths with no decision:**
   - `CICADA_NO_AUTH=true` together with `App::tokens` or `host_auth`. Decision 5 says "it … naming both", which reads two ways, and the scenario covers only the flag and `=yes`.
   - `App::tokens` with no token lines. Does "it lists no tokens" apply per call or to the merged text?
   - Line numbers across several calls.
4. **Spec deltas leave contradictions:**
   - Some MODIFIED titles and scenarios become false: "Without a tokens file `serve` stays open", "…from a tokens file", "No file", "A missing file". Use RENAMED.
   - Some untouched parts still name the file: the app spec's "An operator flag on `serve`" (spec.md:339-343; code at command.rs:49 and :134), "The host sees where `serve` listens" (:917-930), and sample-execution :42 and :61. The sample gains `SAMPLE_TOKENS` and `host_auth` but has no delta.

## Notes

- The Crates line misses `cicada-axum`: `BEARER` (routes.rs:660) names `serve --tokens-file`, openapi.rs:337 asserts that text, and `docs/openapi.json` gets regenerated. The Impact also misses the rustdoc of `cicada-client` (actor_api.rs:20).
- "Docs this breaks" misses `skills/cicada/SKILL.md:85` and `examples/tests/skill/evals.json:87,90`.
- Merging several `App::tokens` calls goes beyond what the Why needs. `node_config` sets the precedent: the last call wins. That removes the rule for a hash repeated across calls and the question of line numbers.
- The sample with both `API_TOKEN` and `SAMPLE_TOKENS` runs two bearer checks on one header. Say what that does, or refuse it.

## Questions for the owner

- Q1: May the sample image start open when nothing is set? My pick: no.

## Not checked

I ran no builds or tests. I did not read the guides in full or the list of E2E compose nodes.
