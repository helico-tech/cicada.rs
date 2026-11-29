Verdict: pass

Reviewer: claude-opus-5-5, same family as the builder (owner: no GPT reviewers since 2026-11-28).

## Round 1 finding

1. Fixed. `SECRET_SCRIPT` (`docker/map.rs:250`) now sets `umask 077` only in the subshell around `dd`, so the command keeps the image's umask. I ran the script at head in `alpine:3` with `--read-only`, a tmpfs at uid 1000 mode 0700 and `--user 1000:1000`. The command printed `0022`; the key file was `400` with its 5 bytes; an empty file was `644` with 0 bytes; a file the command made was `644`. The unit test checks the script's shape, and the E2E test now expects `umask 0022` (busybox prints it that way). The `ContainerSpec::secret_files` doc and the handoff now say the command keeps the image's umask.

## Notes

1. `docker/mod.rs:307-312`: the 304 path now writes nothing, which was round 1's note. But dropping the loser's attach can still close the container's stdin (`StdinOnce`) before the winner has written. The container then exits 1 with "the secret files did not arrive": a failed job, no leak and no mixed files. This needs two turns starting the same container at once. It does not block.
2. The new doc lines (an image without `/bin/sh` gives `InvalidSpec`; one without `dd` or `chmod` exits 1 with a `cicada:` message) match `kind_of` (400 maps to `InvalidSpec`) and the script's `|| fail`. No test proves them, and no scenario asks for one.

## Whole change, briefly

All six tasks are ticked. Every scenario in the three spec deltas names a test (fake/unit, actor or E2E). The version is 0.27.1 in `Cargo.toml`, both skills, `plugin.json` and `openapi.json`, above the 0.27.0 release now on local main. `CHANGELOG.md` has the Added entry. The diff touches no protected docs. The handoff matches the code at head.

## Not checked

I ran no test suite, clippy, fmt, E2E or gate. I tried no image other than alpine, and no Podman.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
