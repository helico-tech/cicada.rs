# Tasks

Fast lane (the release script and its tests only). Version: none (no crate changes; leave every version place and
`CHANGELOG.md` alone).

- [x] 1. **Retry the lookup.** In `publish_github` of `scripts/gate.py`, after `gh release create`, call
  `one_release` up to 5 times with a short pause between tries (about 2 s; make the pause a class or module constant
  so tests can set it to 0), also when `gh` exited non-zero. Stop at the first non-empty result. Verify:
  `python3 -m unittest scripts.test_gate_release` from the repo root, or the discover line in task 3.
- [x] 2. **Say why.** When every try comes back empty, the `GateError` says either that `gh release create` failed,
  with its exit code and stderr, or that it exited 0 but GitHub listed no draft for the tag after N tries; the
  message says a rerun of the release resumes. Verify: as task 1.
- [x] 3. **Tests** in `scripts/test_gate_release.py`, with the fake `gh` the file already uses: a draft that shows up
  only on the second lookup is published in one run; a draft that never shows up after a successful create fails
  with the empty-lookup message; a failed create with no draft fails with the exit code and stderr. Verify:
  `python3 -m unittest discover -s scripts -p 'test_*.py'`.
- [x] 4. **Handoff and finishing checks** (ADR 0083: no gate). `docs-handoff.md` says `None` (no user-visible
  change; maintainers only) and `Version: none`. Run the script tests once more; commit.
