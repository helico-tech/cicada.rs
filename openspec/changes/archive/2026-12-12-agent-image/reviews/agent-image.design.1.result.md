Verdict: not yet

## Blocking

B1. Labels (design, decision 3). The settings' prefix only names a container; agent-run (decision 3) sets no labels. The suite's teardown (`e2e/src/lib.rs`, `remove_labelled`) removes only labelled things, so agent containers leak after a panic or Ctrl-C. Decide: sweep `name=^cicada-rs-e2e-agent-` in the class hooks and `teardown`, and check "no container left" with it.

B2. The claude-code step (decision 3) fails as written. ENTRYPOINT `cicada-sandbox run` with command `--version` runs `cicada-sandbox run --version`, which clap refuses (exit 6: `main.rs` has `version` on the top command only). It also contradicts "each a `command` run of the `command` image". Make it a command run through `agent-run` on the claude-code image, argv `claude --version`, answering `completed`, with a scenario.

B3. `Crates: cicada-e2e` (proposal, Impact) meets nothing of agent-run, so `status.py` may build this beside agent-run, before its API is on main. Name `cicada-agents` too: fixes found in Docker land there.

## Notes

1. "The binary is static" and "The command image" have no step. Musl's `ldd` may not call a static-pie static; running in Debian and Node (no musl loader) proves it. Let the completed run's result carry `id -u`, `/proc/1/cmdline` and the owners of `/work` and `/out`.
2. A `FROM scratch` `sandbox` stage with only the binary keeps a user's tagged image small.
3. `before_all` runs under `TEST_TIMEOUT` (240 s); a cold build may not fit. Build beside `build_image`.
4. Say whether `agent` gets a home: Claude Code writes under `$HOME`.
5. Docs: no `AGENTS.md` Map row for `images/`; the root `.dockerignore` comment and the proposal's "a `.dockerignore`" disagree with the design; "those of the fake runtime" is untestable.

## Questions

None.

## Not checked

No image built, no Docker (as asked). Musl `ldd` and Claude Code's needs are from memory. agent-run's code is unwritten; I read its design only.
