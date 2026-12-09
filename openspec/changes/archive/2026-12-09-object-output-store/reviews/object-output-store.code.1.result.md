Verdict: fix needed

## Blocking

1. `openspec/changes/object-output-store/docs-handoff.md:33` and the rustdoc at
   `crates/cicada-containers/src/outputs/objects.rs:67-68` say "`read_logs` 3 and one per page it reads". The owner
   accepted a departure: `read_logs_once` (objects.rs:247-251) lists every block it crosses, and design.md now says
   "3 + pages + 1 per block crossed". So the handoff is untrue for any read that crosses a 1000-page block. Example:
   `a_page_rolls_into_the_next_block_after_1000_pages` reading from 664 makes 2 block lists. Fixed: both texts add "and
   1 list per block crossed".

## Notes

1. `two_first_writers_start_one_generation` races on `InMemory`, where nothing waits between `read_gen` and
   `create_gen`, so the two tasks mostly run one after the other. Then no test proves the branch of `create_gen` that
   takes the winner's id on `AlreadyExists`, or its `None` → restart. A `before` hook on the `/gen` Create that creates
   `gen` first would pin it.
2. `read_header` (objects.rs:301-323) reads later ranges without pinning the version. A `put_file` of the same long path
   with a new mode between two ranges can join two versions into a mode neither had. This needs a header over 4 KiB,
   so it is rare. Fix: `if_match` with the first range's e_tag, and restart on `Precondition` (both test backends
   check it).
3. The rustdoc's cost list leaves out `remove` of nothing (2) and the extra reads for headers over 4 KiB.
4. `scripts/ci/feature-builds.sh` line 5 is 141 columns.

## Checked and correct

The append guard under racing writers, because keys follow the page before (it also holds if a list is stale). The
call id and the re-read of `gen` after the write (`an_append_that_overlaps_a_remove…` fails without it). The cleanup
never deletes the live generation: it lists first, and `list` and `prefix_matches` match whole key parts in 0.14.2.
Crash leftovers, lowercase keys, error mapping, and that no message holds a key or path. Every spec scenario has a
test. Version, CHANGELOG, generated openapi.

## Not checked

I ran no tests, did no E2E and used no case-sensitive disk. I did not look at the content of RUSTSEC-2026-0542, or
at cloud backends.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
