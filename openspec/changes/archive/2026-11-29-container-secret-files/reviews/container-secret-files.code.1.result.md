Verdict: fix needed

Reviewer: claude-opus-5-5, same family as the builder (owner: no GPT reviewers since 2026-11-28).

## Blocking

1. `crates/cicada-containers/src/docker/map.rs:249` (`SECRET_SCRIPT`). The script runs `umask 077` and then `exec "$@"`. The umask carries across `exec`, so the job's command runs with umask 0077 instead of the image's default (0022). Every file it writes, to a volume, a bind mount or its outputs, is then private to its uid. That is not "the command Docker would otherwise run" (design decision 5, the container-docker spec), and nothing documents it. How to see it: I ran the script in `alpine:3` with `--read-only`, a tmpfs and `--user 1000:1000`, and the command printed `0077`; the same image without the wrapper prints `0022`. Fixed means: the command gets the umask it would have without the wrapper. For example, save it with `old=$(umask)` and run `umask "$old"` before `exec`, or put the 077 only around `dd`. Also add a check: the E2E command, or a unit test on the script, prints `umask` and expects the image's default.

## Notes

1. `docker/mod.rs`, `start_found`: when `start_id` gets a 304 (another caller started the container since the inspect), it still writes the files to stdin. If two starters both attached, their streams can mix. Returning `Ok` without writing on a 304 would match "a started container gets no files". This only happens with concurrent turns.
2. `spec.rs`, the `secret_files` doc says a distroless image fails at start "as its exit and stderr say". In fact Docker refuses the start with 400 ("exec: /bin/sh: no such file"). The container stays `Created` with exit 127 and no logs, and `InvalidSpec` names the reason. The handoff's "fails at start" is accurate.
3. Fake `start` on a flagged container logs `Start`, not `StartWithFiles`. That is the same behaviour; I mention it only because task 1 is worded that way.

What I checked: a stdin-only attach to a `StdinOnce` container ends right after stdin EOF while the command keeps running, so `start_with_files` does not wait for the container to exit. An empty file works with busybox `dd`.

## Not checked

I did not run the test suite, clippy, fmt or the E2E class, and I made no Podman or non-busybox `dd` runs beyond alpine.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
