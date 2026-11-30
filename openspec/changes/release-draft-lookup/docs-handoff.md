# Docs handoff for release-draft-lookup

Version: none. This change touches no crate and is not released.

## What changed

None for users of the library: only maintainers running `scripts/gate.py release` see it. After `gh release create`,
the release driver looks the draft up to 5 times, 2 s apart, before it gives up, so a GitHub list that lags behind the
create no longer stops the release. When the draft never shows up, the error says whether `gh release create` failed
(its exit code and stderr) or exited 0 while GitHub listed no draft, and that a rerun of the release resumes. The tests
in `scripts/test_gate_release.py` prove the three cases.

## Blocking

None.

## Status

`python3 -m unittest discover -s scripts -p 'test_*.py'` run on the branch head; no prose is needed.
