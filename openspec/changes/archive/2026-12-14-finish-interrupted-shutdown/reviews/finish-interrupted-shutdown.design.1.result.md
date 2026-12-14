Verdict: ready for tasks

No blocking findings. Moving the drain into one owned task at the transition addresses both lost waiters without changing turn cancellation or G6. Strict OpenSpec validation passed.

Notes

- In design.md, decision 1, scope “prevents new admissions” to the existing dispatch and lease checks. ActorSystem::run_due_turns in runtime/system.rs has its own cancellation token, bypasses lifecycle checks and is outside the node tracker. Keep that behavior distinct from Worker’s tracked manual batches.
- In decision 3, name projection hints explicitly. ActorSystem::changes remains open until the host closes the store. A closed projection stream alone cannot prove its runner stopped because stop closes those hints before the drain. Check that subsequent source changes no longer invoke rows.
- In specs/node-view/spec.md, “No caller remains”, assume a unique node ID and successful removal. The existing shared-row scenario allows another node to heartbeat under that ID. A failed remove_node should still log and let all waiters observe Stopped.
- In the no-waiter tests observe Stopped before issuing another stop, with a bounded virtual-time wait. Otherwise an implementation that resumes cleanup only on another call could pass.

No owner questions.

I checked the design, lifecycle code, existing tests, relevant specs and adjacent proposals. I did not run Rust tests or reproduce the reported failures.
