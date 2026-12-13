Verdict: not yet

## Blocking

1. **The kept scenario contradicts the new rule, and two tests break without being named.** In `specs/agent-run/spec.md` the modified requirement now says a `command` run drops its tools unchecked. Its kept scenario "A host's policy gives a bad server" still says the run is refused with `tool.invalid`, for any harness. In `crates/cicada-agents/tests/run.rs`, `a_host_policys_bad_server_is_refused_with_the_cause` and `a_host_policys_bad_app_section_is_refused_with_the_cause` assert `tool.invalid` "for either harness". Their `command` case is `spec(json!({}))`, a command spec without a profile. After decision 1 that case passes the check. Fix: limit the scenario to a `claudeCode` run. Add a line under the design's Tests saying the `command` case of those two tests now passes the check, with neither part saved.

## Notes

1. Marks: the tool marks a host added (`tool <server>/<tool>`) stay in `resolved.marks`. They end up in the run's record and in the `trifecta` re-check of stored inputs. Say so in decision 1. My pick is to keep them: it is the safe side, and it matches how dropping the LLM section works.
2. Docs handoff: the sentence the design names ("the run gives the door the policy's tools") is not in `docs/guide/agents.md` as far as I found. Name the real ones:
   - ~418–421: "The run checks them again … refuses a bad one with `tool.invalid`". This now holds only for `claudeCode`.
   - ~499–500: "the catalog gives it no tools". This now holds for any policy.
3. Rustdoc to change, besides the `door` help:
   - the `AgentRun` doc ("a spec of either harness whose MCP servers…", "the door also gets the saved check's MCP servers");
   - `Resolved::tools` and `Resolved::app` in `policy.rs`;
   - `Checked::tools` ("whatever the harness");
   - the `main.rs` module doc ("`door` is the run's route to the LLM").
4. Breakage "None" is too strong. Since 0.39.0, a host policy's tools reached a `command` run's door at `/mcp`, and a bad one refused a `command` run. Give both one line in the CHANGELOG.
5. The `/ready` test fits in `tests/egress.rs`. Its `serve` already starts a door with no key file (line 125).

## Questions for the owner

None.

## Not checked

- I ran no tests and no Docker.
- I did not read ADR 0097 in full, or the build worktree of `door-price-tiers`.
- I did not check whether `AGENTS_VERSION` needs a raise. I took decision 2 as written.
