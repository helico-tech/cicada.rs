Verdict: fix needed

## Blocking

1. `scripts/capture-tui.py:51` still starts the sample with `serve --store … --listen 127.0.0.1:0` and no opt-out. It also drops every `CICADA_*` variable (line 40), so `CICADA_NO_AUTH` cannot reach the node either. After this change the node exits with code 2, and the script waits for `Listening on` until it times out. This is the docs-assets capture that `docs/assets/README.md:24` runs. To see it: `git grep -nw serve e3f9b626 -- scripts`. Fixed when the script passes `--no-auth` (a throwaway node on loopback in a temp directory).

## Security sweep (no finding)

- No path starts `serve` open without the explicit opt-out. `settings::auth` is the only gate. `run_with` calls it before the store opens. `App` defaults to `tokens: None, host_auth: false`. `CICADA_NO_AUTH` opts out only on an exact `true` (trimmed); any other non-blank value is an error.
- Empty or comment-only `App::tokens` fails. The sample calls `host_auth` only when `API_TOKEN` is non-blank, and its bearer layer wraps the whole API. The Dockerfile sets no `CICADA_NO_AUTH`. Only the E2E compose defaults to it.
- No token text leaks. Parse errors give line numbers only. `App` and `SampleConfig` print only booleans in `Debug`. The error for both sample variables quotes no values. The 401/403 details are fixed strings. The start log prints only counts.

## Notes

1. `SampleConfig::from_vars` runs for every command, so `API_TOKEN` with `SAMPLE_TOKENS` also refuses `worker`, the operator commands and `--help`. The spec scopes this to `serve`. It fails closed, but it goes beyond the design.
2. Some doc comments run past 120 columns, and rustfmt does not wrap comments: the `App::http` rustdoc ("`/ready` is answered…") in `lib.rs`, the module doc of `tokens.rs`, and one line of ADR 0090.
3. `SingleNode::with_file` (`e2e/src/docker.rs`) has no caller any more. The builder noted this.
4. E2E compose: setting `API_TOKEN` alone now fails with the conflict error until `CICADA_NO_AUTH=false` is set. This fails closed, and the compose comment says so.

## Not checked

I ran no tests and checked no gate evidence. I did not run the E2E compose stack by hand with `API_TOKEN`. I did not read the archived Host/Origin design reviews.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
