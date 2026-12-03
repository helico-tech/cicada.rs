Verdict: pass

## Blocking

None. Round 1's blocking finding is fixed:

1. `scripts/capture-tui.py:51-52` now starts the throwaway sample with `serve ... --types sync,reports,cicada.dead-letters --no-auth`. `--no-auth` is a `serve` flag of the App (`settings.rs:36`, checked first in `settings::auth`, line 309), so the node starts open on loopback in its temp directory. Line 41 also drops `SAMPLE_TOKENS` next to `API_TOKEN`. A shell that sets either one can no longer reach the node, so it cannot trip the sample's `API_TOKEN`/`SAMPLE_TOKENS` conflict or meet the opt-out. `CICADA_*` was already filtered out, so a stray `CICADA_NO_AUTH` or `CICADA_TOKENS_FILE` from the shell cannot reach it either.

The fix breaks nothing. Only these two lines changed. No other script, docs asset or E2E file starts `serve` without auth: `git grep` finds only the Dockerfile entrypoint (configured by env) and the sample tests, which already pass `--no-auth` or tokens.

## Notes

1. Round 1's notes still stand and are not blocking: `SampleConfig::from_vars` refuses both variables for every command, not only `serve`; some doc comments run past 120 columns; `SingleNode::with_file` has no caller.
2. The script's comment on line 39 ("No user configuration, credentials ... enter this capture") is still true and now also covers `SAMPLE_TOKENS`.

## Not checked

I ran no tests and did not run a capture. I relied on the builder's report: a real capture exited 0, and the script tests passed (133 OK). I did not check gate evidence for `1ec71fee`. I did not read the diff again beyond `e3f9b626..1ec71fee`.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
