# Docs handoff for sandbox-door-command

Version: 0.39.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A `command` run may name an egress profile. It gets a door without the LLM: `cicada-sandbox door` in its own container,
as a Claude Code run's door, which serves only `GET /ready`, the `CONNECT` proxy for the profile's hosts and the MCP
endpoint (unused: `tool.harness` stays). It reads no key, answers `/v1/messages` and `/v1/messages/count_tokens` with
404 as any other path, and counts no request. The runner already gave every harness's program the proxy variables at
the door (`HTTPS_PROXY`, `HTTP_PROXY` and lowercase, `http://run:<token>@door:8080`, and `NO_PROXY`/`no_proxy`); a
`command` program gets no `ANTHROPIC_BASE_URL` or `ANTHROPIC_API_KEY` from the runner.

- The spec's own rule `egress.harness` is gone. The catalog answers its LLM section for a `command` spec with a
  profile, resolved as for a `claudeCode` spec without a model or budget (the `defaultModel` and the default budget);
  only its door settings are used: `image`, `egressNetwork` and `doorLimits`. A `command` spec without a profile gets
  none, as before, and a host policy's section for it is still dropped unchecked.
- The run keeps and checks a `command` spec's section when it has a profile (`llm.invalid`), checks the profile's hosts
  as for any run (`egress.invalid`, the LLM upstream's host included, though the door has no upstream), and refuses a
  `command` spec with a profile and no section with the new rule `egress.door`, listed after `egress.invalid`.
- `DoorRequest` gains `without_llm` (`withoutLlm`), false when absent. With it, `door.json` holds `format`, `token`,
  `egress` (and `mcp`, never set for a command run), and no `upstream`, `keyFile`, `budget`, `prices`, `betas` or
  `serverTools`; the `secret` step reads no key secret and saves only the token; the door gets no `/in/key`.
- The run file names the door (`http://door:8080`) and the token for both harnesses.
- The end of such a run has `egress` (tunnels and refused names), `doorOutputs`, and an `llm` with no request and cost
  0, which keeps the proxy's refusals by rule (`egressHost`, `egressPrivate`, `egressPlainHttp`, `egressToken`,
  `egressBusy`). `budgetExceeded` cannot happen.
- A host without an API key may write an LLM section whose key secret it never fills: its `command` runs' doors read no
  key; only a Claude Code run would end `notStarted` (`door`).
- `cicada-sandbox`: `DoorFile`'s `upstream`, `key_file`, `budget` and `prices` are `Option`s, given all together or not
  at all (a partial set exits 2 naming the missing fields), `server_tools` and `betas` only with them; `format` stays 1.
  New `DoorFile::without_llm(token)`, `DoorFile::has_llm()`, `DoorFile::has_model(model)`; `DoorFile::key_path`
  answers `Option<PathBuf>`.
- `AGENTS_VERSION` is 5 (types' version is the host's `VERSION` plus 5).

Public items: `DoorRequest::without_llm`, `DoorFile::without_llm`, `DoorFile::has_llm`, `DoorFile::has_model`;
changed: `DoorFile`'s four LLM fields, `DoorFile::key_path`, `AGENTS_VERSION`. Rustdoc changed: `Refusal` (rule table),
`Resolved::llm`, `CatalogConfig::llm`, `Catalog`, `RunSpec::egress`, `RunSpec::tools`, `RunSpec::check`, `AgentRun`,
`AGENTS_VERSION`, `DoorRequest`, `DoorContainer`, `DoorFile`, the `door` module, `Door::open`.

Proven by `a_command_run_with_a_profile_gets_a_door_without_the_llm`, `a_door_request_without_the_field_has_the_llm_part`,
`a_command_spec_with_a_profile_keeps_and_checks_its_section`, `a_command_spec_with_a_profile_and_no_section_is_refused`,
`a_command_spec_gets_no_llm_section` and `the_run_and_its_container_have_their_contracts`
(`crates/cicada-agents/tests/run.rs`); `a_command_spec_with_a_profile_gets_the_section_for_its_door`
(`tests/llm.rs`); `a_command_spec_with_a_profile_passes_its_own_check` (`tests/spec.rs`);
`a_door_without_the_llm_tunnels_and_answers_the_llm_endpoints_404` (`crates/cicada-sandbox/tests/egress.rs`);
`a_bad_config_exits_2_before_it_listens` (`tests/door.rs`); `a_command_run_with_a_door_waits_and_gets_none_of_it`
(`tests/runner.rs`); on Docker, `AgentRunDockerTest`'s `a_command_runs_egress_goes_through_its_door`
(`e2e/tests/suite/agent_run_docker.rs`). No guarantee row changes; no doctest of the guides breaks.

## 1. The spec's fields

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`, the bullets of `egress` and `tools`.

**Text.** `egress` (from 0.37.0; for a `command` run from 0.39.0) names an egress profile: the hosts the run may reach
besides the LLM, through its door. `tools` stays "(from 0.37.0, Claude Code only)".

## 2. The list of run rules

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`, the paragraph "The rules, in the order they are
checked, …" (about line 136).

**Text.** Drop `egress.harness` from the spec's own check. The run's own after the policy: `llm.missing`,
`llm.invalid`, `egress.invalid`, `egress.door`, `tool.invalid`, `input.size` and `trifecta`.

## 3. The LLM section

**Where.** `docs/guide/agents.md`, `The LLM section`: its first paragraph, and the sentences "A `command` spec gets no
section." and "… and drops a `command` spec's." (about line 187).

**Text.** "From 0.37.0 a Claude Code run needs the catalog's `llm` section, and from 0.39.0 so does a `command` run with
an egress profile, whose door takes its `image`, `egressNetwork` and `doorLimits` from it; a `claudeCode` spec without
one is refused with `llm.missing`, a `command` spec with a profile with `egress.door`." And: "A `command` spec with an
egress profile gets the section as a `claudeCode` spec that names no model or budget; one without a profile gets none.
… the run checks it again in its saved `check` step (`llm.invalid`), for a `command` spec with a profile too, and drops
the section of a `command` spec without one."

**Caveats.** A host without an API key (one that runs only `command` runs) still writes an LLM section; its key secret
may stay unfilled, as a `command` run's door reads no key.

## 4. Egress profiles

**Where.** `docs/guide/agents.md`, `Egress profiles and marks`: "From 0.37.0 a Claude Code spec may name an egress
profile", and the bullet "Only a `claudeCode` run can name a profile, as only it has a door: a `command` spec with one
is refused with `egress.harness`."

**Text.** "From 0.37.0 a Claude Code spec, and from 0.39.0 a `command` spec, may name an egress profile …". Replace the
bullet: "A `command` run with a profile gets a door without the LLM: it serves only the proxy, reads no key and has no
budget. It needs the policy's LLM section for the door's image, network and limits: without one the run refuses it
with `egress.door`. Use it for a setup step with network, such as `npm ci`, or a scanner that asks `api.osv.dev`. Its
program reaches the hosts through the proxy variables, as an agent's tools do (a link to `Egress through the
door`)."

## 5. The run's door

**Where.** `docs/guide/agents.md`, `The run's door`: "From 0.37.0 each Claude Code run has a door: …", and "A `command`
run has no door, nor a run set up before 0.37.0."; the next paragraph on `/in/door.json`; and `Running a run`, where a
Claude Code run's door is described.

**Text.** "From 0.37.0 each Claude Code run has a door, and from 0.39.0 each `command` run with an egress profile …".
"A `command` run without a profile has no door, nor a run set up before 0.37.0." After the `door.json` field list: "A
`command` run's door has no LLM part: its `door.json` has only `token` and `egress`, no `upstream`, `keyFile`,
`budget`, `prices`, `betas` or `serverTools`; there is no `/in/key`, and the `secret` step reads no key secret. The
door answers the LLM endpoints with 404, as any other path. The four LLM fields come all together or not at all; a
partial set exits 2, naming the missing ones." In `Running a run`: a `command` run with a profile starts its door
before its agent as a Claude Code run does; its end has `egress`, `doorOutputs` and an `llm` without requests, which
keeps the proxy's refusals by rule.

**Caveats.** A `command` run cannot end `budgetExceeded`. `tools` stay Claude Code only (`tool.harness`): the program
would need the door's MCP URL and token besides the proxy.

## 6. Versions

**Where.** `docs/guide/agents.md`, `Versions`: "`AGENTS_VERSION` is 4 since 0.38.0, …".

**Text.** "`AGENTS_VERSION` is 5 since 0.39.0, which gives a `command` run with an egress profile a door without the
LLM part (`DoorRequest`'s `withoutLlm`), which a node of 0.38 would not replay; 4 since 0.38.0, …", with a link to the
upgrade to 0.39.0.

## 7. Architecture

**Where.** `docs/architecture.md`, the `cicada-sandbox` row ("runs in each Claude Code run's door container: it reads
`/in/door.json` and the real key from a file beside it, … serves the Anthropic messages and token-counting endpoints")
and the `cicada-agents` row ("carried to a `claudeCode` run as `ResolvedLlm`", "for a Claude Code run it reads the
key's and the MCP servers' secrets once", "runs a Claude Code run's door", "4 since 0.38.0").

**Text.** `cicada-sandbox`: "runs in each run's door container, a Claude Code run's or a `command` run's with an egress
profile: it reads `/in/door.json`, and with its LLM part the real key from a file beside it, … and, with the LLM part,
serves the Anthropic messages and token-counting endpoints behind the run token; without it, only the proxy and MCP."
`cicada-agents`: "carried to a `claudeCode` run, and to a `command` run with an egress profile for its door's settings,
as `ResolvedLlm`"; "for a run with a door it reads the key's (not for a `command` run's) and the MCP servers' secrets
once"; "runs the run's door (a Claude Code run's, or a `command` run's with an egress profile, without the LLM part)";
"5 since 0.39.0".

## 8. The upgrade note

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.39.0` above `Upgrade to 0.38.0`; and in `Upgrade to
0.37.0`, the list of rules that names `egress.harness` (about line 378) may get "(gone in 0.39.0)".

**Text.**
- Record the agent contract snapshots again (`CICADA_UPDATE_CONTRACTS=true`): `AGENTS_VERSION` is 5, so the agent run,
  container and door types' versions rise by one. In a rolling upgrade the nodes of 0.39.0 take the three types over
  once one has registered.
- Move the catalog's `llm.image` to this release's door image before a host gives a `command` spec a profile: a door
  image older than 0.39.0 refuses a `door.json` without the LLM part and exits 2, and the run then ends `failed` with
  the reason `door` only after the runner's 5-minute wait for the door.
- `egress.harness` is gone. Code that matched it gets a door for the run, or `egress.door` when the policy answered
  without an LLM section; a host's own policy answers a `command` spec with a profile with a section
  (`ResolvedLlm::new(&config, &config.default_model, None)`), as the catalog does.
- `cicada-sandbox` users: `DoorFile`'s `upstream`, `key_file`, `budget` and `prices` are `Option`s, and
  `DoorFile::key_path` answers an `Option`. `DoorFile::new` still builds a file with the LLM part.

## Blocking

None.

## Status

Ran: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p cicada-agents
--all-features`, `cargo test -p cicada-sandbox --all-features`, `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents
-p cicada-sandbox --no-deps`, `openspec validate sandbox-door-command --strict`, and `cargo test -p cicada-examples
--doc`, `--test docs` and `--test skill` (after the rebase onto main at `ecb74655`), `cargo test --workspace`, and the
E2E class `AgentRunDockerTest` (13 passed, the new step included); all pass. All prose above is proposed text; none of
it is written yet.
