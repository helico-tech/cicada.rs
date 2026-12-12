Verdict: pass

## Blocking findings

None.

## Notes

1. `crates/cicada-sandbox/src/harness.rs` (`drive`, the new `if writing { write_prompt.await?; }`): the write is not
   raced against the program's exit. If the program exits without reading a prompt larger than the pipe buffer, while
   a process it started keeps stdin open unread and has its stdout and stderr redirected, the write never ends. The
   group kill then never comes either, because it runs only after `drive` returns. Before, `child.wait()` returned and
   dropping the writer closed stdin. This follows decision 3 as written and needs an unlikely setup (`sh`'s `&` gives
   `/dev/null` as stdin; Node's spawn pipes stdin by default). Dropping the run still recovers. A later change could
   select over the write and `child.wait()`, and drop the writer when the program exits.
2. `run_program`: on a normal end, `group.kill()` runs after `child.wait()` has reaped the leader. When no group member
   is left, the id is free during that short window. Reuse needs a pid wraparound to a new group leader, so this is
   negligible. Still, the "cannot hit a reused id" in the design is true only for later kills.

## Checked

- All 3 tasks are ticked, and their work is in the diff.
- Each of the 4 spec scenarios has a test.
- The error, drop and normal-end paths of the `Group` guard. Drop order is not a problem: the leader is still a zombie
  when the group is killed.
- `cfg(unix)` gating, including the `cfg(all(test, unix))` test module.
- `nix` is a Unix-only workspace dependency.
- The changelog entry is in the 0.35.0 section (no v0.35.0 tag exists).
- Versions are 0.35.0 in `Cargo.toml`, both skills and `plugin.json`.
- No protected docs are in the diff. The docs handoff matches the code and names tests that exist.

## Not checked

- I ran no tests and no gate, as the brief says. This includes the builder's 3 runs and the check that no processes
  were left behind.
- Windows compilation of the non-Unix `Group`.
- The behaviour of the `claude_code.rs` harness under the new group, beyond sharing `run_program`.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
