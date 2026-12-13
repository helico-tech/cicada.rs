Verdict: pass

## Blocking findings

None.

## Notes

1. `e2e/README.md:95` is 173 columns: the text after the new sentence ("; and a command run whose `/out/result.json` …")
   was not rewrapped to the 120 columns the rest of the paragraph keeps. Wording only.
2. The step's worth as a regression test rests on bookworm's git 2.39 refusing the mirror (builder: not checked). That
   is expected, because git before 2.45 does not know `extensions.refStorage` in a version-1 repository and refuses to
   open it. A one-off `git clone` in `debian:bookworm-slim` against such a mirror would confirm it, if anyone wants
   proof.
3. Checked and true: both clones read the mirror with the image's git. These are `check_out` in `runner.rs`
   (`clone --no-hardlinks`) and `build` in `changes.rs` (`clone --bare --shared`, which runs on every run with
   changes, even an empty one). So `changes.error == None` together with `base == commit` proves the second clone, as
   decision 3 says. Reftable tables made by the host's git are 0644 (I checked with the host's git 2.54), so the
   mirror can also be read by uid 10001 on a Linux Docker Engine.

## What I checked

- Tasks 1–3 are ticked, and each one's work is in the diff.
- The one spec scenario is covered by `a_run_checks_out_of_a_reftable_mirror_on_both_images`, which is registered in
  the class.
- The Dockerfile changes only the two `FROM` lines. The door stays pinned, and `fake-claude` follows `claude-code`.
- The version is 0.40.1 in `Cargo.toml`, `Cargo.lock` (14 packages), both skills, `plugin.json` and `openapi.json`.
  The CHANGELOG has a `## 0.40.1 — unreleased` section with a Fixed entry.
- No protected docs are in the diff. `e2e/README.md` is not protected.
- The handoff is true to the code: `agents.md:1352` is the only `bookworm` in the docs, and the status says that no
  prose has been written.

## What I did not check

I ran no tests, fmt, clippy or E2E. I relied on the builder's report for those and for the image builds and their git
2.47.3. PostgreSQL: not run.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
