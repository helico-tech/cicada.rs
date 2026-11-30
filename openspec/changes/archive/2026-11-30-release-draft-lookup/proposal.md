# Proposal

## Why

`gate.py release v0.28.1` (2026-11-30) pushed the tag and created the draft GitHub Release with both assets, then
stopped with "creating the draft failed:" and an empty reason. `publish_github` looks the draft up once, right after
`gh release create`, and GitHub's release list did not show it yet. A rerun found the draft and published it, so no
harm was done, but the release looked failed and needed a second run.

## What Changes

- After `gh release create`, look the draft up a few times with a short pause before calling it a failure, and say
  in the error whether `gh` itself failed (its exit code and stderr) or only the lookup came back empty.

## Out of scope

- Other GitHub API calls of the release, and the release steps themselves.

## Lane

Lane: fast

## Order

After `http-actor-system`.

## Impact

Crates: none.

`scripts/gate.py` (`publish_github`) and its tests in `scripts/test_gate_release.py`.
