Verdict: fix needed

## Blocking

1. `openspec/changes/docker-secret-files-start/docs-handoff.md:29-30`, also `CHANGELOG.md:514-516` and `:60`. Untrue
   handoff text. The upgrade-guide text says hosts on 0.28.1 to 0.36.3 were hit through "an agent run's door". But
   the door container is new in 0.37.0 ("Each Claude Code run now starts its door in a container of its own"). At
   `v0.36.3`, `crates/cicada-agents/src` has no `door.rs`, and `git grep secret_files v0.36.3 --
   crates/cicada-agents/src` finds nothing. The `Fixed` entry puts the door's lost usage next to "Every release from
   0.28.1 to 0.36.3 has it", and the summary sentence reads the same way.
   Fixed when: the upgrade text names only a host's own long-running containers with secret files. The `Fixed` entry
   and the summary keep the door out of the history of released versions, or say it was found in this release's
   door.

## Notes

1. The fix is sound. bollard 0.21.1 splits one upgraded connection. After `write_all` and `shutdown()` every byte is
   in the kernel, and a stdin-only attach gets nothing back, so the full close loses nothing. `start` takes the same
   path with no files. The trait docs ("before its command runs") stay true.
2. The E2E step matches its scenario. `cat > /dev/null` before the marker proves stdin closed. A late start skips the
   log checks but still removes the containers. The other three scenarios keep their existing steps.

## Not checked

I ran no tests, E2E or `openspec validate`. I did not read Docker's `daemon/attach.go`; I relied on the design and the
builder's measurements. Only OrbStack was measured: not Docker Desktop, a rootless daemon or a TCP/TLS
`DOCKER_HOST`, where a proxy may handle the full close differently.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
