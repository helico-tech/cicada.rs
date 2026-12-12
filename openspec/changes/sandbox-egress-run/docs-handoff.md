# Docs handoff for sandbox-egress-run

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A Claude Code run now uses the egress profile its spec names. The node gives the run's door the profile's hosts; the
runner points the agent's programs at the door's proxy; and the run's end says what passed and what was refused.
Before this change a run that named a profile reached no host but the door.

Public items:

- `cicada-agents`: `DoorRequest.egress: Vec<EgressEntry>`, taken from `Resolved.egress` of the saved check and written
  into `/in/door.json`'s `egress`. It is left out of the JSON when empty. `DoorRequest::new` sets none.
- `cicada-agents`: `RunEnd.egress: Option<RunEgress>`. `RunEgress` has `tunnels` and `refusedHosts` (names by count,
  at most 32, as the door counts them). It is none for a run without a door, when the door's usage could not be read,
  or when the door wrote no `egress` (no host listed and no tunnel asked for). The refusals by rule (`egressHost`,
  `egressPrivate`, `egressToken`, `egressPlainHttp`, `egressBusy`) stay in `RunEnd.llm.refusals`.
- New refusal rules, in the list on `Refusal`:
  - `egress.harness`: the spec's own check, after `egress.name`. It refuses a `command` spec that names a profile,
    because only a Claude Code run has a door.
  - `egress.invalid`: the run's own check, after `llm.invalid`. It refuses a `claudeCode` run whose resolved profile
    has a host the door would refuse, or the LLM upstream's host on any port. Only a host's own policy can hand one;
    the catalog refuses such a profile when it loads.
- `cicada-sandbox` runner: with a door (whatever the harness) it sets `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and
  `http_proxy` to `http://run:<token>@<door host>:<port>`, over an image's own value. It sets `NO_PROXY` and
  `no_proxy` both to one list: the image's own entries of `NO_PROXY` then `no_proxy`, without duplicates or empty
  entries, then `localhost`, `127.0.0.1` and `::1` when missing, then the door's host. Without a door it sets none of
  them.
- `cicada-sandbox` runner: Claude Code's `settings.json` sets `skipWebFetchPreflight: true` in every run.

Proven by, in `crates/cicada-agents/tests/run.rs`: `the_door_gets_the_profiles_hosts`,
`a_run_replayed_after_its_check_gives_the_door_the_saved_hosts`, `a_host_policys_bad_profile_is_refused_with_the_cause`
and `the_ends_egress_is_what_the_doors_proxy_did`; `a_command_spec_with_a_profile_is_refused` in `tests/spec.rs`;
`a_read_without_egress_has_none` and `a_newer_doors_unknown_fields_pass` in `src/usage.rs`. In
`crates/cicada-sandbox/tests/runner.rs`: `a_run_with_a_door_points_the_program_at_its_proxy`, `both_no_proxy_names_get_the_images_lists_merged` and
`a_run_without_a_door_sets_no_proxy_variable`, and `both_names_get_the_merged_list_with_loopback_and_the_door` in
`src/runner.rs`. End to end:
`a_runs_egress_passes_a_listed_host_only` of `AgentRunDockerTest`. The recording of the pinned Claude Code 2.1.346 is
`openspec/changes/sandbox-egress-run/recording.md`.

The run's and the door's contract snapshots are recorded again at version 4 (`AGENTS_VERSION` stays 3). No guarantee
row changes. No doctest, link or skill route breaks.

## 1. A profile in use, for the agents guide

**Where.** `docs/guide/agents.md`, the egress profile subsection that `sandbox-egress-catalog`'s handoff proposed
under `The run spec and its catalog`; and the list of rules.

**Text.** The substance:

- Only a `claudeCode` run can name a profile. A `command` spec that names one is refused with `egress.harness`. This
  replaces the earlier handoff's bullet "A `command` setup run that needs a private mount and a profile … is refused
  like a Claude Code one": such a spec is now refused by its own check, before the trifecta rule.
- The node gives the door the profile's hosts. The runner sets the four proxy variables (`HTTPS_PROXY`, `HTTP_PROXY`
  and their lowercase names) to the door's proxy, with the run token as the password, and puts the door's host in
  `NO_PROXY` and `no_proxy`, with the image's own entries of both and the loopback names (`localhost`, `127.0.0.1`,
  `::1`). So Claude Code's own calls to the door, and the agent's calls to servers it runs itself, go straight, and
  every other request goes through the proxy.
- A tool reaches a listed host only if it honours these variables and asks for a tunnel (`CONNECT`), as most HTTP
  clients do for `https` URLs; the E2E test shows it with `curl`, and the recording with Claude Code's WebFetch. A
  plain `http://` request that a tool sends to the proxy without a tunnel is refused (`egressPlainHttp`): use
  `https`. A tool that ignores the variables, or connects to an IP address, gets no route out (the run's network is
  internal).
- WebFetch's preflight is off in every Claude Code run. It would ask `api.anthropic.com` whether a domain may be
  fetched, and no profile may list that host.
- The run's end: `egress.tunnels` is the tunnels the door opened. `egress.refusedHosts` lists the names it refused, so
  an author sees which hosts the run asked for and its profile lacks. The refusals by rule are in `llm.refusals`:
  `egressHost` for a name or port the profile does not list (or an IP address), `egressPrivate` for a listed name
  with only private addresses and no `private` on its entry.
- `egress.invalid`: a host's own policy that sets `Resolved.egress` itself gets the door's checks at the run's check,
  as the catalog applies them when it loads.

An example of an end, from `the_ends_egress_is_what_the_doors_proxy_did`:

```json
"egress": {"tunnels": 1, "refusedHosts": {"elsewhere.example.com": 1, "src.example.com": 2}}
```

**Caveats.** An agent image older than 0.37.0 runs, but its runner sets no proxy variable, so the agent reaches no
listed host. Rebuild the image. The run file is unchanged. Node's built-in `fetch` ignores `HTTPS_PROXY` unless
`NODE_USE_ENV_PROXY=1` is set: an image whose own Node tools fetch with it sets that variable itself (Claude Code's
own WebFetch honours the proxy, as the recording shows).

## 2. The egress network, for operations

**Where.** `docs/operations.md`, the agent runs' part, next to the egress network of the LLM section.

**Text.** The substance:

- The catalog's `egressNetwork` must route out to the hosts of the profiles, as it does to the LLM upstream.
- A host on a private address (a registry in the operator's network, a service on the egress network) needs
  `private = true` on its entry. Without it the door refuses the name (`egressPrivate`). Keep such a profile's marks
  in mind: a profile with a private entry counts as `private` unless the catalog marks it otherwise.
- The door looks names up as absolute names, so a name that exists only in the door's `/etc/hosts` does not resolve.
  Give it in DNS (on Docker, a network alias on the egress network resolves).

**Caveats.** None.

## Blocking

None.

## Status

Code review 1: the merged no-proxy list, the loopback names, and a test that a newer door's unknown fields are read;
the E2E README covers the new step and the fake `claude` image's build, which now needs Debian's apt mirror.

Built on `main` at `6c6c145d`. Passed: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D
warnings`, and with `--all-features` for `cicada-agents` and `cicada-sandbox`; `cargo test --workspace` with PostgreSQL
(5144 passed, 0 failed), which covers `cicada-examples`' doctests, `--test docs` and `--test skill`;
`bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-egress-run --strict`; and
`CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest` (9 passed, 0 failed). All text above is proposed; no protected prose
is written.

Code review 2, on head `d7b183db`: passed `cargo fmt --all --check`; `cargo clippy -p cicada-sandbox -p cicada-agents
-p cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test -p cicada-sandbox -p cicada-agents
--all-features` (374 passed, 0 failed); `cargo test -p cicada-examples --test docs` (11 passed);
`openspec validate sandbox-egress-run --strict`; and `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest` (9 passed,
0 failed), run again as the review changed the E2E step's expected `NO_PROXY`. Its notes changed docs and line wraps
only.
