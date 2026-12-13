Verdict: not yet

Round 1's B1 and B2 are settled. Decision 2 matches the code (`catalog.rs` 453-474, `Checked::llm`, `door_llm`, `DoorSecret::read` → `door_files`; the door's image, network and limits come from `request.llm`). Every requirement round 1 named has a full MODIFIED delta, and `openspec validate` passes.

## Blocking

1. **A runner scenario contradicts the change's main path.** In `openspec/specs/sandbox-runner/spec.md`, the scenario "A command run with a door" says the program starts "without the door's URL or key in its environment". "The runner points the agent at the door's proxy" gives it both, as `http://run:<token>@door:8080` in `HTTPS_PROXY`. It never mattered before; now it is the feature. Do: add a sandbox-runner MODIFIED delta that says "without `ANTHROPIC_BASE_URL` or `ANTHROPIC_API_KEY`, with the proxy variables". Correct the doc of `a_command_run_with_a_door_waits_and_gets_none_of_it` (`tests/runner.rs` 1099) to match.

## Notes

1. agent-run "The agent gets the door, not the key" covers only `claudeCode`. A command run's run file needs the door's URL and token too. Widen it.
2. agent-spec "The catalog gives the LLM" has no scenario for the new answer: a section for a `command` spec with a profile, none without one.
3. The rows for `llm.missing`, `llm.invalid` and `egress.invalid` in the `policy.rs` table (part of the contract snapshot) say "a `claudeCode` spec". Add `egress.door` to the guide's list of run rules (`agents.md` line 145) as well.
4. Decision 2: say whether a host policy's profile for a command run may list the LLM upstream's host. The door has no upstream, but "A host's policy gives a bad profile" refuses it. Keeping it is simplest.

## Question for the owner

- If `door-subscription-token` is dropped, a host without an API key must write an LLM section with a key it never has, just to get a proxy. Is that acceptable?

## Not checked

Builds, tests, E2E, Factory's catalog.
