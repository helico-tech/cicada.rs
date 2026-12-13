Verdict: not yet

## Blocking

1. **Wrong outcome for files that did not arrive.** design.md, Decision 2, says the actor ends the container `failed`. It does not. The wrapper's exit 1 is `Exited { code: 1 }`, and the actor ends it `exited` with code 1 (`actor/mod.rs`, `follow`). `docs/guide/containers.md` (Secret files) agrees: "sees that as the command's own exit 1". Left in, this error would spread to the tasks, the changelog and the handoff. Fix: "ends it exited with code 1, with `cicada: the secret files did not arrive` in its logs, as today". Nothing else blocks.

## Notes

1. The check "each has its file" races the wrapper, which writes the file after the start returns. Suggest the command `cat >/dev/null; echo stdin ended; cat /run/secrets/key; exec sleep 300` with `logs_hold`. It proves the file and the closed stdin without `docker exec`.
2. "Within seconds" in the spec cannot be tested. Use "within 10 seconds", as design.md does.
3. "About 99%" needs 21% or more hangs per start. At 13% it is about 94%. On native Linux the step may pass before the fix.
4. `start` of a `secret_files` container takes the same attach path. Start one of the twenty with `start`, or name it in the scenario.
5. This change shares `cicada-e2e` with `sandbox-actor-tool`, which is in build. So this fix waits for that change to land.

## Questions for the owner

- Q1: `Release: now` will ship all of 0.37.0 (16 changes) when this lands. Intended?

## Not checked

- No Docker run.
- No log backs the 13–30% hang rate. The folder has only drop (0/60) and delay (0/30).
- Not measured on TCP/TLS, Docker Desktop or rootless Docker. Moby's `daemon/attach.go` (docker-v29.4.0) sends nothing back on a stdin-only attach: no reset.
