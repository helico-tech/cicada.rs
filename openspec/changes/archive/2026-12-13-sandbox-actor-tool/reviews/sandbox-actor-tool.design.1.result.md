Verdict: not yet

## Blocking

B1. `ToolReply`'s wire form clashes with the code (design decision 2; spec "A reply", "An error reply"). `ReplyRoute::send` to an actor needs a `#[serde(tag = "type")]` family whose type names the inbox accepts (`cicada-actors/src/reply.rs`). `{"result": …}` / `{"error": "…"}` is neither: a payload under which type name? It is the recorded contract. Fix: name type names and payloads (e.g. `result {value}`, `error {message}`, the inbox's `expire`) in design and scenarios.

B2. A reply to a gone inbox fails the target's whole turn (architecture.md failure table: send to an absent instance, `failed`, no effects): after limit + 1 min, and for any second reply, as the inbox is deleted at once, so "a second reply is dropped" cannot hold. No scenario. Fix: drop the delete at once (every inbox stops at its expiry); add a scenario for a reply after expiry; rustdoc and handoff: reply from a self-message's turn when the work must stand, as `ReplyRoute::send` advises.

B3. Contract's home open: "the crate's contracts" vs handoff "docs/reference/contracts if …". Every `cicada.*` type is there; AGENTS.md keeps generated references with the producing change. Fix: a task for `docs/reference/contracts/cicada.tool-inbox.json`, drift-checked in `cicada-agents`.

B4. Inbox created, expiry send fails: it lives forever. Fix: delete it, logged, with a test.

## Notes

N1. Order stale: "Before agent-inputs" (archived). Use `flow-ended-at`, and fix its "After".
N2. `ActorTool` (proposal, ADR 0097) vs `ActorTools`. "Refused": `Err` or panic? 1.5 s allowed?
N3. `tools_router` takes one provider; the E2E host serves `echo` (`sandbox-app-tools-run` decision 3). Does `lookup` replace it?
N4. Log the store's real error, as `cicada-axum` does.

## Questions

Q1. Drop the delete at once (my pick), or keep it and document the failing second reply?

## Not checked

Claude Code's MCP timeout against 110 s; `TestActors` driving a polling handler; nothing built or run.
