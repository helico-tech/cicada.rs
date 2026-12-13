Verdict: not yet

## Blocking

1. **Decision 2's reason is false** (design.md, Decision 2). The digest pins the base layers only. `apt-get install git` still takes git from the live trixie and trixie-security archives. On the pinned `debian:trixie-slim` the candidate is `1:2.47.3-0+deb13u1` from deb.debian.org. So "the same git and the same packages each time" is untrue, and so is the "not taken: tags alone" reason. Rewrite it with the real trade: the pin fixes the base layers and Node 24.x.y; git stays 2.47.x because trixie is stable; base fixes wait for someone to raise the digest (say who, and when). Keep the false promise out of the CHANGELOG and the handoff.

## Notes

1. "Transcript shows that commit" passes on the runner's own `Checking out <commit>` line (runner.rs:447). Write `git rev-parse HEAD` into `result.json` under a schema instead.
2. The changes step clones the mirror again (`changes.rs` `build`: `clone --bare --shared`). Set `"changes": true` on the command run. Build the mirror as Factory does: bare (`clone --mirror --ref-format=reftable`), with two branches that differ only in case.
3. Simpler host check: no version parsing (here: `git version 2.54.0 (Apple Git-157)`). If `git init --ref-format=reftable` fails, panic naming the 2.45 need.
4. Proposal: "To decide" still lists the digest question; no out-of-scope line; `Crates: none` though `cicada-e2e` changes.
5. The spec's "pinned by digest" has no scenario.

## Questions for the owner

- Do Factory's runs use `changes: true` (note 2)?

## Checked / not checked

Checked: trixie's git 2.47.3, as another user, clones a read-only bare reftable mirror with case-twin refs, both plain and `--bare --shared`. Both index digests match today's. Not checked: building either target, Claude Code or fake-claude on trixie, the E2E suite, the bookworm failure.
