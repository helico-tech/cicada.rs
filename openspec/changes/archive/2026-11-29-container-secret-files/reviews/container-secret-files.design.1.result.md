Verdict: not yet

## Blocking

1. **The script hides its own failures.** design.md decisions 5 and 6. Decision 6 says an image without `dd` "fails at start, and the container's exit and stderr say so". It does not, because `dd ... 2>/dev/null` also sends the shell's own error to /dev/null. I checked this on Docker 29.4 with alpine: when the tmpfs is not writable by the user (the ownership case decision 6 names), the container exits 1 and prints nothing; with no `dd` on PATH it exits 127 and prints nothing. Fix: add `|| { echo "cicada: cannot write $path" >&2; exit 1; }` after `dd` (or drop the redirect and filter its stats), add a scenario "the tmpfs is not writable", and add it to the E2E.
2. **`Unsupported` from `start_with_files` has no path in the actor.** design.md decision 7 and container-actor spec. A host's own runtime that relies on the default method returns `Unsupported`. `start_failed` refuses only `InvalidSpec`, so the actor retries 7 times with backoff and then ends `runtimeErrors`. `Unsupported` from `make_dirs` ends `notStarted` right away. Treat it the same way and add a scenario.

## Notes

- The script's exit 1 for "did not arrive" looks the same as the command's own exit 1. After a write that breaks, the next step adopts the exited container and reports `exited 1`, with no retry. Document this, or pick a distinct exit code.
- `follow` calls `start` on a container that is still `Created`. With the flag set, that runs the command with no files. Either say this is intended, or refuse it.
- The runtime spec can be read two ways: is a running container given bad files `Ok` or `InvalidSpec`? Pick an order: status first, or the stateless checks first.
- The argv rule in decision 5 does not match how Docker merges an empty list. Docker treats an empty command (`Some(vec![])`) as no command, so it uses the image's. It treats an empty entrypoint as no entrypoint, but still uses the image's command. State the rule by "empty or not set", and test it in `map.rs`.
- Size: at the 5-task limit. Acceptable.

## Questions for the owner

- None that block. Exit code: keep 1, or use a distinct one?

## Not checked

- Whether bollard 0.21 half-closes the attach stream on shutdown. The `end` line makes this matter less.
- Attaching before start on Docker 25 (API 1.44).
- How long `dd bs=1` takes for 1 MiB.
- Runtimes other than Docker.
