# Run agents

An agent run puts one agent program in a container on one task and answers once
([ADR 0097](../adr/0097-an-agent-sandbox.md)). The program is Claude Code or a plain command. Its container is on a
network of the run's own with no route out, mounts only what the host's catalog names, and runs under the run's
limits. Three parts make a run, and a fourth a run with a door:

- **The spec and its check** (`cicada::agents`): an author writes a `RunSpec` in plain JSON, and the host's
  `RunPolicy` checks it for that author and resolves its names. `Catalog` is the ready-made policy.
- **The run** (`cicada::agents`): `AgentRun`, a [flow](actors.md#flows) under a type name of the host, runs one agent
  container as its child and answers with a `RunEnd`.
- **The runner** (`cicada-sandbox`): the program inside the container, `cicada-sandbox run`. It runs the agent program,
  writes its events and checks its result. [Build an agent image](#build-an-agent-image) with it.
- **The door** (`cicada-sandbox door`): a container of its own beside each Claude Code run's agent, and beside a
  `command` run's with an egress profile. It holds the real key, passes the agent's requests to
  the LLM within the run's budget, and is the agent's only way to the hosts and tools the catalog allows
  ([the run's door](#the-runs-door)). A `command` run's door has no LLM part: it is only the proxy to its hosts.

**Command runs and Claude Code runs work end to end.** A Claude Code run reaches its model through its
door; the agent gets only a run token that opens this run's door. Cicada's tests prove the token, the door's rules and
its refusals with a fake `claude` and a fake upstream; no run against the real API is part of them. A recording on
2026-12-13 sent four real runs of the pinned Claude Code through the door to the API: each ended as expected, and the
door's count equalled Claude Code's own cost and the published prices to the nano-dollar. A Claude Code run needs the
catalog's [door section](#the-door-section) and its [LLM section](#the-llm-section); without the last it is refused
(`llm.missing`).

**Without Rust, use [the stock server](server.md#run-agents).** It hosts these runs from a catalog file, as
`cicada.agent-run`. This guide has the catalog and what a run does, and for a host of your own the Rust API.

Turn on the features `agents` and `docker` of `cicada` ([install](../how-to/install.md#choose-the-features)), and `test`
in dev-dependencies for `FakeRuntime`. They bring `cicada::actors`, to start runs, and `cicada::containers`, for the
container runtime and the output store. Generate the rustdoc with `cargo doc -p cicada-agents --no-deps`;
[`tests/run.rs`](../../crates/cicada-agents/tests/run.rs) tests each behaviour of the run.

## The run spec and its catalog

An agent run takes one fixed spec. An author writes it as plain camelCase JSON, `RunSpec`:

```json
{"harness": {"kind": "command", "argv": ["sh", "-c", "make test > /out/report.txt"]},
 "image": "node-agent", "prompt": "Run the tests and report",
 "instructions": {"AGENTS.md": "Be brief."}, "skills": {"review": {"SKILL.md": "Review the change."}},
 "inputs": {"task.json": "{\"id\": 7}"}, "mounts": ["mirror"],
 "checkout": {"mount": "mirror", "commit": "4f2a9c1"},
 "limits": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296, "outputBytes": 104857600},
 "outputSchema": {"type": "object", "required": ["summary"]}}
```

- `harness` is `{"kind": "claudeCode", "model"?, "models"?, "maxTurns"?, "budget"?, "serverTools"?, "effort"?}` or
  `{"kind": "command", "argv"}`. `models` lists the [other models](#the-models-of-a-run) that the run may use, as for
  its subagents. `budget` is what a Claude Code run may spend on the LLM, in USD with at
  most 6 decimal places (`2.5`); without it the run gets the catalog's default. `serverTools` names the API's
  [server tools](#server-tools) of the catalog's LLM section that the run may use, such as `web_search`. `effort` is
  Claude Code's `--effort`: `low`, `medium`, `high`, `xhigh` or `max`; another level fails to parse,
  naming them. A higher level thinks longer and spends more of the budget. Without it, Claude Code's own default
  (`medium` on Claude Opus 5.5). A run with `effort` on an agent image whose runner does not know it ends `failed` with
  `badInput`. The catalog sets no highest level; the budget bounds what a higher level costs.
- Only `harness`, `image` and `prompt` are required. A field the spec does not know fails to parse.
- `image`, `mounts` and `egress` are names in the host's catalog. A spec holds no secret, image reference, host, path
  or URL.
- `instructions` and `inputs` map a file name to its text. `skills` map a skill name to its files. A large or binary
  input comes by reference in `storedInputs`: files of an earlier run's `/out` ([stored inputs](#stored-inputs)).
- `egress` names an [egress profile](#egress-profiles-and-marks) of the catalog: the hosts the run may reach besides the
  LLM, through its door.
- `tools` (Claude Code only) names the tools of the catalog's [MCP servers](#mcp-servers-and-the-apps-tools) that the
  run may use, each `<server>/<tool>`, such as `github/create_issue`, or `app/<tool>` for the app's own.
- `checkout` names a commit of a Git repository on one of the spec's mounts.
- `changes: true` (only with a `checkout`) asks for what the agent changed in `/work`, as one patch
  against the checked-out commit ([the changes in the answer](#the-changes-in-the-answer)). The patch may be at most a
  quarter of the run's `outputBytes`.
- `limits` asks for a time, CPU in thousandths of a core, memory, output bytes and `inputBytes`, the
  stored inputs' bytes; a limit left out takes the catalog's default.
- `outputSchema` is the JSON Schema (draft 2020-12) that the run's result must match.

The host checks a spec for its author with a `RunPolicy`: `policy.check(&spec, &author).await` gives a `Resolved` (the
image reference, the mounts read-only at their targets, the checkout and every limit set), or a `PolicyError`:
`Refused(Refusal)`, with a fixed `rule` such as `image.unknown` and a `message` that names the item, or `Unavailable`
when a policy of the host's own cannot answer now. The ready-made policy is `Catalog`, from config that a host writes in
Rust or reads from any format serde reads, such as TOML. This catalog refuses a spec that asks for 3 hours:

<!-- doctest
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@25
# let full: RunSpec = serde_json::from_value(serde_json::json!({
#     "harness": {"kind": "command", "argv": ["sh", "-c", "make test > /out/report.txt"]},
#     "image": "node-agent", "prompt": "Run the tests and report",
#     "instructions": {"AGENTS.md": "Be brief."}, "skills": {"review": {"SKILL.md": "Review the change."}},
#     "inputs": {"task.json": "{\"id\": 7}"}, "mounts": ["mirror"],
#     "checkout": {"mount": "mirror", "commit": "4f2a9c1"},
#     "limits": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
#     "outputSchema": {"type": "object", "required": ["summary"]}
# }))?;
# let resolved = catalog.check(&full, &Author::new("ann", ["writers"])).await?;
# assert_eq!(resolved.checkout.map(|c| c.target), Some("/mnt/mirror".to_owned()));
# Ok(())
# }
-->
```rust
use cicada::agents::{Author, Catalog, CatalogConfig, PolicyError, RunPolicy, RunSpec};

let catalog = Catalog::new(toml::from_str::<CatalogConfig>(r#"
    [images.node-agent]
    reference = "registry.example.com/agents/node@sha256:4f2a9c1e"
    [mounts.mirror]
    kind = "volume"
    source = "factory-mirror"
    target = "/mnt/mirror"
    [limits]
    default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
    max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
    [groups.admins.max]
    time = "PT8H"
"#)?)?;

let spec: RunSpec = serde_json::from_value(serde_json::json!({
    "harness": {"kind": "claudeCode"}, "image": "node-agent", "prompt": "Fix the build", "limits": {"time": "PT3H"}
}))?;
let Err(PolicyError::Refused(refusal)) = catalog.check(&spec, &Author::new("ann", ["writers"])).await else {
    panic!("3 hours are over the maximum of an author whose groups set none");
};
assert_eq!(refusal.rule, "limits.time");
assert_eq!(refusal.message, "time PT3H: over the author's maximum, PT2H");
assert!(catalog.check(&spec, &Author::new("bo", ["admins"])).await.is_ok());
```

An author's maximum per limit is the largest of their groups' that set it, else the catalog's. A limit the spec does
not set takes the lower of the default and that maximum. An image entry may also set `pull` (`ifMissing`, the default,
`never` or `always`).

An image entry may also set `runtime`: the OCI runtime its runs' containers run under, such as `runsc` for
gVisor, so an agent with a shell does not share the machine's kernel. Only the host's catalog names it; a spec with a
`runtime` field fails to parse. `Catalog::new` refuses a malformed name with a `CatalogError` for `images.<name>`. The
Docker daemon must have the runtime, or the run's container fails to create and the run ends `notStarted`. Register
`runsc` with `--overlay2=none` ([the `runtime` field](containers.md#runtime-calls)). Without it the container's writes
stay inside gVisor, and a run ends `failed` (`noEndFile`) with a message that says the runtime may have kept them. No
run under `runsc` is part of Cicada's tests.

```toml
[images.node-agent]
reference = "registry.example.com/agents/node@sha256:4f2a9c1e"
runtime = "runsc"
```

The rules, in the order they are checked, are listed on `Refusal` in the rustdoc. The spec's own check
(`RunSpec::check`) comes first: `spec.size`, `spec.text`, `spec.depth`, `input.name`, `input.reserved`, `input.count`,
then per stored input `input.name`, `input.reserved`, `input.outputs` and `input.path`, then `instruction.name`,
`skill.name`, `skill.path`, `harness.argv`, `checkout.commit`, `checkout.mount`, `egress.name`, `tool.name`,
`tool.harness`, `changes.checkout` (changes asked without a checkout) and `schema.invalid`. Then the catalog's:
`image.unknown`, `mount.unknown`, `egress.unknown`, `tool.unknown`, `limits.time`, `limits.cpu`, `limits.memory`,
`limits.output`, `limits.input`, `llm.model`, `llm.serverTool`, `llm.budget` and `trifecta` last, once every part is
looked up. Then the run's own, in its saved `check` step, whatever the policy: `input.outputs` and `input.missing`
before the policy, and `llm.missing`, `llm.invalid`, `egress.invalid`, `egress.door`, `tool.invalid`, `input.size` and
`trifecta` after it. A host can match on `rule`; `message` is for the author.

- Images and mounts are open to every author. A host that keeps one for a group wraps `Catalog` in its own
  `RunPolicy`.
- A group with a lower maximum lowers it for its members on purpose. Put guests in no other group that sets the limit.
- Limits have floors, as Docker reads 0 as no limit: time and output above 0, `cpuMillis` at least 10 and
  `memoryBytes` at least 6 MiB. `inputBytes` is 16 MiB when the catalog leaves it out, and may be 0, which refuses any
  stored input.
- `Catalog::new` refuses a mount target that is, holds or lies in `/in`, `/out`, `/work`, `/tmp` or another mount's
  target, with a `CatalogError` that names the entry. A mount that a spec names twice is mounted once.
- A mounted repository may belong to any user, as long as the run's user can read it. The runner tells git to trust it
  for its own clones of it, and trusts no other repository. The agent's program gets no such trust: to
  use git on the mount itself, it adds the mount to `safe.directory` in its global git config. To clone a repository
  with a work tree from the mount, it adds `<mount>/.git` too.

### The door section

Every Claude Code run has a [door](#the-runs-door), and so has a `command` run with an
[egress profile](#egress-profiles-and-marks). The catalog's `door` section says how to run it. Without the section, a
`command` spec with a profile is refused with `egress.door`. Its fields:

- `image`: the door's own image, as an agent image's entry (a `reference`, `pull`, an optional `runtime`); a spec cannot
  name it. Build it from the `door` target ([build an agent image](#build-an-agent-image)).
- `egressNetwork`: an existing Docker network of the operator's with a route out, which each door joins; a letter or
  digit, then `A-Za-z0-9_.-`.
- `limits`: the door's `cpuMillis` (500 by default, at least 100) and `memoryBytes` (512 MiB by default, at least
  64 MiB). The door holds up to 8 request bodies of up to 32 MiB at once, 256 MiB in all, so with less memory than the
  default a Claude Code run with large requests can lose its door. The default memory goes with the default CPU: the
  door starts one worker thread for each CPU it gets, and each thread needs memory of its own. Raise `memoryBytes`
  when you raise `cpuMillis` to several CPUs.

`Catalog::new` checks the section, but not that the egress network exists, as the node does not reach Docker then.

A host that runs only `command` specs needs this section and no `llm`: no upstream, no key and no prices. This catalog
lets a scanner reach one host:

```toml
[images.scanner]
reference = "registry.example.com/agents/scanner@sha256:4f2a9c1e"

[egress.osv]
hosts = [{ host = "api.osv.dev" }]

[door]
image = { reference = "registry.example.com/agents/door@sha256:9b1d0c3a" }
egressNetwork = "agents-egress"

[limits]
default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
```

### The LLM section

A Claude Code run also needs the catalog's `llm` section. Without it, a `claudeCode` spec is refused with
`llm.missing`. A catalog with `llm` and without `door` does not load. Its fields:

- `upstream`: the LLM's base URL, `https`, or `http` only to a loopback address; no user, query or fragment.
- `keySecret`: the name of the secret that holds the real key, or a subscription's token (`keyKind`), in the host's
  [secret store](#the-secret-store): one or more of `A-Za-z0-9._-`, not `.` or `..`.
- `keyKind`: what that secret holds. `apiKey`, the default: an API key or a gateway's key, which the door
  sends as `x-api-key`. Or `oauthToken`: a Claude subscription's OAuth token, such as `claude setup-token` gives, which
  the door sends as `Authorization: Bearer` with the beta `oauth-2025-04-20`
  ([ADR 0107](../adr/0107-a-subscription-token-at-the-door.md)). Another value fails the catalog, naming both.
- `models`: the price of each model that a spec may name, by its full model ID: `input`, `output`, `cacheWrite5m`,
  `cacheWrite1h` and `cacheRead` in USD per million tokens, `serverToolRequest` in USD per request, `contextTokens`
  and an optional `above`: a prompt size `tokens` and the five token prices past it (`input`, `output`,
  `cacheWrite5m`, `cacheWrite1h`, `cacheRead`). `tokens` is above 0 and below `contextTokens`, and no price of the step
  is lower than the model's own; else the catalog fails, naming the model and `above`. `defaultModel` is one of the
  models.
- `betas`: the `anthropic-beta` values the door lets through.
- `budget`: `default`, what a run gets when its spec asks none, above 0, and an optional `max`, the most a spec may
  ask; without `max` a spec may ask at most `default`.
- `serverTools`: the API's [server tools](#server-tools) a spec may ask for.
- `keepThoughts`: `false` keeps [no thoughts](#keep-no-thoughts) of the model; `true` when it is left out.

Amounts are USD numbers of at most 6 decimal places; more fail the catalog. In Rust they are whole micro-dollars
(`ModelPrices.input` is 4,000,000 for $4), and a step is a `PriceStep`, set by `ModelPrices::above`. `Catalog::new`
checks the section as the door checks its `door.json`, so a catalog that loads gives doors that start. A `max` under
`default` fails the catalog (`llm.budget`).

A `claudeCode` spec gets `Resolved.llm`, a `ResolvedLlm` with `model`, the spec's or the `defaultModel`, and the prices
of that model and of those in the spec's `models`; its run file names them. The catalog refuses a model it does not
price with `llm.model`, and a spec's budget of 0, over `max`, or over `default` without `max`, with `llm.budget`.
A `command` spec with an egress profile gets a `Resolved.llm` too, for its door's settings; its door has no LLM and
reads no key. One without a profile gets none.

A host's own policy builds it with `ResolvedLlm::new(&door_config, &llm_config, model, budget)`, which applies the same
rules, and adds the spec's `models` with `.models(&llm_config, models)`; without that call the run has its own model
alone. Or it builds it with `ResolvedLlm::door_only(&door_config)` for a `command` spec when it has no LLM. The run
checks it again in its saved `check` step (`llm.invalid`), and drops that of a `command` spec without a profile.

The two sections, from the rustdoc example of `LlmConfig`:

```toml
[door]
image = { reference = "registry.example.com/agents/door@sha256:9b1d0c3a" }
egressNetwork = "agents-egress"

[llm]
upstream = "https://api.anthropic.com"
keySecret = "anthropic-key"
defaultModel = "claude-opus-5-5"
betas = [
    "claude-code-20250219", "interleaved-thinking-2025-05-14", "context-management-2025-06-27",
    "per-turn-control-2026-07-01", "mid-conversation-tool-changes-2026-07-01",
    "thinking-token-count-2026-05-13", "effort-2025-11-24", "thinking-display-updates-2026-08-18",
    "advanced-tool-use-2025-11-20", "fallback-credit-2026-06-01",
]
budget = { default = 20 }
[llm.models.claude-opus-5-5]
input = 4
output = 20
cacheWrite5m = 5
cacheWrite1h = 8
cacheRead = 0.2
serverToolRequest = 0.01
contextTokens = 1000000
[llm.models.claude-haiku-5-5]
input = 0.1
output = 0.5
cacheWrite5m = 0.125
cacheWrite1h = 0.2
cacheRead = 0.01
serverToolRequest = 0.01
contextTokens = 1000000
above = { tokens = 100000, input = 0.5, output = 2.5, cacheWrite5m = 0.625, cacheWrite1h = 1, cacheRead = 0.05 }
[llm.serverTools.web_search]   # Claude Code's WebSearch; marks untrusted and exit by default
```

- The betas are the ten the pinned Claude Code sends. A spec here may name one of the two models, or both. The prices
  are from Anthropic's price page on 2026-12-13; check them against the current price list before you use them.
- Give each model its prices, and a step (`above`) where its price rises past a prompt size, as Claude Haiku 5.5's
  five times past 100,000 tokens; without a step, its highest tier, long context included, so the door's count is not
  lower than the bill. The door counts each answer by its own prompt: its input, cache-write and cache-read tokens
  together. A step needs a [door image](#build-an-agent-image) that knows `above`.
- Name models by their full IDs (`claude-opus-5-5`), never an alias such as `opus`: the door refuses an alias, and
  the catalog refuses a spec's alias with `llm.model`.
- Every request of the pinned Claude Code asks `max_tokens` 128,000. An answer cut short counts that as output and,
  when it saw no input counters, the model's whole context as 1-hour cache writes: $10.56 a cut on
  `claude-opus-5-5` above, and $1.32 on `claude-haiku-5-5`, whose context window is above its step, so a cut counts at
  the step's prices. Leave room for that in the budget ([the budget](#the-budget)).
- The budget is one cap for the whole catalog, not one per group of authors as the limits are. A host that wants one
  per group wraps `Catalog` in its own policy.

**A subscription's token.** `keyKind = "oauthToken"` is opt-in, for a developer's own runs on their own machine. A
subscription is for its holder's own use, and Cicada does not tell that use from another's, so do not set it on a node
that runs other people's specs. The token stays at the door as a key does: the agent gets only the run token. The
budget still counts at the section's prices: on a subscription it is a cap on use, not a bill. A token that expires or
is revoked fails the run's requests as a bad key does (`401` from the upstream). An `oauthToken` run needs a door image
that knows `keyKind`. This kind is checked by tests before a fake upstream and by a real Claude Code run against
the API.

```toml
[llm]
keySecret = "claude-subscription"   # holds the token that `claude setup-token` printed
keyKind = "oauthToken"
# … upstream, models and the rest as above
```

### The models of a run

A run uses the models that its spec names, and no other: `model`, or the catalog's `defaultModel`, and those in
`models`. Each must be in the catalog. This run works with Claude Opus and may give parts of its work to Claude Haiku:

```json
{"harness": {"kind": "claudeCode", "model": "claude-opus-5-5", "models": ["claude-haiku-5-5"]},
 "image": "node-agent", "prompt": "Review the change"}
```

Claude Code asks for a subagent's model by a short name. The runner points each name at a model of the run: the first
one whose ID has that name, and else the run's `model`.

| What Claude Code asks for | The run above | The same run without `models` |
| --- | --- | --- |
| Its own model, and that of a subagent without a name | `claude-opus-5-5` | `claude-opus-5-5` |
| `opus` | `claude-opus-5-5` | `claude-opus-5-5` |
| `haiku` | `claude-haiku-5-5` | `claude-opus-5-5` |
| `sonnet`, `fable` | `claude-opus-5-5` | `claude-opus-5-5` |

- **Name a cheaper model when subagents should use one.** Without `models`, each subagent costs what the run's model
  costs.
- **An agent file that names a model by its full ID** asks for that ID. The door refuses it with a `403` when the run
  does not name it, and `llm.refusals.model` in the end counts it.
- **Claude Opus 4.6 needs one beta more**: add `context-1m-2025-08-07` to the `betas` of the catalog. Claude Code sends
  it when a short name points at `claude-opus-4-6`, or at an Opus ID whose version it does not know, such as
  `claude-opus-5-6` or `gateway/claude-opus`. Without the beta the door refuses these subagents, and `llm.refusals.beta`
  counts them. The beta allows prompts of up to a million tokens, so give the model a `contextTokens` of 1000000, and a
  step (`above`) if long prompts cost more. The other models of Claude 4.5 to 5.5 do not need it.
- **This needs an [agent image](#build-an-agent-image) of this version.** An older one does not point the names, so the
  door refuses a subagent of another model. A run with `models` ends `failed` with `badInput` there.

### Keep no thoughts

Claude Code writes down what the model thinks. When your team may not store that, turn it off for every run of the
catalog:

```toml
[llm]
keepThoughts = false
```

The runner then drops the thoughts before it writes anything. There are none in the log, the transcript or
`transcript.jsonl`, and none in the copy of the session; the numbers of the events have no gap.

- **The model thinks as before**, and the run costs the same.
- **What a tool returns is kept as it is.** When the agent reads a file with thoughts in it, they are in the log and in
  the session. Such a file is Claude Code's own record of a subagent or of its session, or an older session that you
  gave the run as an input.
- **What the agent writes is kept too**: its files, and a message in which it tells what it thought.
- **A line of Claude Code that the runner cannot read is left out**, as it can hold a part of a thought. So a call of a
  tool can be missing from the log. This is rare: it takes a line that was cut off.
- **Claude Code can go on from such a session, but the model starts without its earlier reasoning.** It has the prompts,
  the calls, their results and the answers, and works out again what else it needs. That can cost tokens, and it can
  come to another choice. The API allows this when all thoughts are left out, as here, and not only some
  ([thinking with tool use](https://platform.claude.com/docs/en/build-with-claude/thinking/reference/tool-use)).
- **Runs that were checked before you turned it off keep their thoughts.** So do the files of earlier runs.
- **An older agent image refuses the run** with `badInput`, so no thought is kept by mistake.

### The secret store

The real key never comes from the spec, the catalog or the agent: the catalog names the secret (`keySecret`), and a
`SecretStore` of the host gives it, through `AgentRuns::with_secrets` ([running a run](#running-a-run)).
`FolderSecrets::new("/run/secrets")`, which the stock server uses for `CICADA_AGENTS_SECRETS`, reads the file
`<folder>/<name>`, which fits Docker's secrets (`/run/secrets`) and a Kubernetes secret's volume. A missing file is
none; a name outside `A-Za-z0-9._-`, or `.` or `..`, is an error and reads nothing. A `Secret` prints as `Secret(..)`.
`get` is synchronous, as a container job reads it when it writes a container's inputs: a host's own store must not block
for long (a file read, or a value it keeps fresh by itself and answers from memory). The same store holds the [MCP
servers'](#mcp-servers-and-the-apps-tools) credentials and the [app's tool route's](#the-apps-own-tools) secret.

### Egress profiles and marks

A Claude Code spec or a `command` spec may name an egress profile, `egress`: a named list of
hosts in the catalog's `[egress.<name>]` that the run may reach through its [door's proxy](#egress-through-the-door).
Each entry is a DNS name, or `*.` and a name for every name below it (not the name itself), a `port` (443 by default)
and `private` (false by default), which lets the name's private addresses (RFC 1918, `100.64.0.0/10`, `fc00::/7`) be
used too and which a `*.` entry may not set. Any author may name any profile; a host that keeps one for a group wraps
`Catalog`.

- The catalog checks each entry by the door's own rule when it loads: no IP address, no port 0. No profile may list
  the LLM upstream's host on any port, as the agent would then reach the LLM around its door, its budget and its run
  token; the run refuses such a profile with `egress.invalid` for a `command` spec too, though its door has no
  upstream. A profile without hosts fails too, with the entry `egress.<name>`.
- A `command` run with a profile gets a door without the LLM: it serves only the proxy, reads no key and has no
  budget. It needs the catalog's [door section](#the-door-section): without one the run refuses it with `egress.door`.
  Use it for a setup step that needs the network, such as `npm ci`, or a scanner that asks
  `api.osv.dev`. Its program reaches the hosts through the proxy variables, as an agent's tools do
  ([egress through the door](#egress-through-the-door)).

**Marks.** Each mount, profile, [server tool](#server-tools) and [tool](#mcp-servers-and-the-apps-tools) brings marks:
`private` (private data), `untrusted` (content from others, which may carry instructions) and `exit` (a way to send
data out). A mount is `private` by default, as it holds the host's data. A profile is `untrusted` and `exit` by default,
and also `private` when one of its entries allows private addresses, which reach the host's network; it is always an
`exit`, whatever its `marks` say. The prompt, the instructions, the skills and the inputs by value bring none: they are
the author's own. A [stored input](#stored-inputs) brings the marks of the run that made it.

**The trifecta rule.** A spec whose parts bring all three marks is refused with `trifecta`, for every author and
harness, and the message names the parts behind each mark. To allow a run, the host marks one part otherwise:
`marks = []` on a mount of public data, `marks = ["exit"]` on a profile of hosts it trusts (a package registry it runs,
say). The marks are the host's statement about its data; Cicada cannot check them.

```toml
[mounts.mirror]          # private by default
kind = "volume"
source = "factory-mirror"
target = "/mnt/mirror"

[mounts.docs]            # public data: no marks
kind = "bind"
source = "/srv/docs"
target = "/mnt/docs"
marks = []

[egress.registries]      # untrusted and exit by default
hosts = [{ host = "registry.npmjs.org" }, { host = "*.crates.io" }, { host = "proxy.golang.org", port = 8443 }]

[egress.internal-registry]   # trusted: only a way out
hosts = [{ host = "npm.corp.example.com", private = true }]
marks = ["exit"]
```

With it, `{"mounts": ["mirror"], "egress": "registries"}` is refused (`trifecta`: private data (mount mirror),
untrusted content (egress registries), a way out (egress registries)); `{"mounts": ["docs"], "egress": "registries"}`
and `{"mounts": ["mirror"], "egress": "internal-registry"}` resolve. `the_guides_catalog_refuses_and_resolves` in
[`tests/egress.rs`](../../crates/cicada-agents/tests/egress.rs) checks these three.

`Resolved.egress` holds the profile's name and hosts, and `Resolved.marks` the parts behind each mark. A host's own
policy sets them itself (`Resolved::new` sets neither) and may call `Marks::check` for the rule; the run checks its
profile again by the door's rules (`egress.invalid`).

### Server tools

A server tool is a tool the API runs itself, such as web search: the agent's request names it, the API runs it and
bills it per request. The LLM section names those a spec may ask for under `[llm.serverTools.<prefix>]`, and
a spec asks for them with `"harness": {"kind": "claudeCode", "serverTools": ["web_search"]}`. The door lets a server
tool through only when the run asked for it, by its type prefix (`web_search` lets `web_search_20250305` through).

- A key is lowercase letters, digits and `_`, and no key may be the start of another (`web` beside `web_search`), as
  the door would let the longer one through under the shorter one's marks; the catalog fails to load with the entry
  `llm.serverTools.<key>`.
- An unknown name is refused with `llm.serverTool`; a name given twice is used once.
- A server tool is `untrusted` and `exit` by default, as a search reads the world and its query goes out, and always an
  `exit`. So a run with a private mount and `web_search` is refused with `trifecta`, naming `serverTool web_search`,
  unless the host marks the mount `[]` or the tool `marks = ["exit"]`.
- No cap of its own: the door counts each request at the model's `serverToolRequest` price against the run's budget,
  an estimate that can be lower than the bill.
- A server tool that asks a model of its own, as the `advisor` does, may name only [a model of the
  run](#the-models-of-a-run). The door refuses another one, and counts it under `model`.
- Claude Code's WebFetch is no server tool: it fetches through the run's egress profile and the door's proxy. Give a
  run the hosts it should fetch with a profile.
- A host's own policy gives them with `ResolvedLlm::new(...)?.server_tools(&config, names)?` and adds their marks to
  `Resolved.marks` itself; the run checks them again (`llm.invalid`).

The door still refuses a server tool's own blocks (`server_tool_use`, `web_search_tool_result`) when a request carries
them back. Claude Code's WebSearch is a single side request, so it sends none, unless the API answers `pause_turn` and
Claude Code continues the turn: a long search may then be refused mid-turn.

### MCP servers and the app's tools

An MCP server gives an agent tools, such as GitHub's `create_issue`. A tool that needs a credential or the
outside world never runs in the agent's container: the run's door reaches the server with the credential, and the agent
never sees its URL or its credential ([tools through the door](#tools-through-the-door)). The catalog names each server
under `[mcp.<server>]`:

- `url`: kept as written, a trailing `/` included; `https`, or `http` only to a loopback address. The door follows no
  redirect, so give the server's final URL.
- `secret`: the secret in the host's [secret store](#the-secret-store) whose value the door sends as `Authorization:
  Bearer`, trimmed of whitespace at both ends; none for a server without a credential. No OAuth flow.
- `tools`: at least one, keyed by the name the server lists, 1 to 64 letters, digits, `_` and `-`. Claude Code names
  each `mcp__door__<server>__<tool>`, which must fit in the API's 64 characters, so a server with a long name leaves
  less room for its tools' names.
- A server's name is 1 to 32 lowercase letters, digits and `-`, and not `app`, kept for the app's own tools. A bad entry
  fails the catalog with `mcp.<server>` or `mcp.<server>.tools.<tool>`.

Each tool's `marks` are required: the tool reaches whatever the server's credential opens, which Cicada cannot see, so
the host says what each tool brings. A read-only tool on public data may be `[]`; one that reads issues others wrote is
`untrusted`; one that writes somewhere others read is an `exit`; one that reads the host's private repositories is
`private`. From the rustdoc example of `McpServerConfig`:

```toml
[mcp.github]
url = "https://api.githubcopilot.com/mcp/"
secret = "github-token"
[mcp.github.tools]
get_issue = { marks = ["untrusted"] }
create_issue = { marks = ["untrusted", "exit"] }
```

**The app's own tools.** The catalog's `[app]` section names the tools an app serves itself
([the app's own tools](#the-apps-own-tools)): the `url` of the node the host merges `AgentRuns::tools_router` into,
`http` or `https` to any host, the route's `secret` (required, the same name the host gives `tools_router`), and the
tools with their marks. A trailing `/` of the URL is dropped and a path in it kept: `http://node/base` gives
`http://node/base/agent-runs/<type>/<key>/mcp`. Use `https` where the door and the node are on different machines. From
the rustdoc example of `AppToolsConfig`:

```toml
[app]
url = "http://factory-node:8080"
secret = "app-tools"
[app.tools]
lookup = { marks = ["private"] }
```

A spec asks for tools with `"tools": ["github/get_issue", "app/lookup"]`. A spec names tools, never a whole server, so
the author and the trifecta rule see what each tool brings.

- A bad name is refused with `tool.name`, a tool of a `command` spec with `tool.harness`, and a server or tool the
  catalog does not list, or an app tool without an `[app]` section, with `tool.unknown`. A tool given twice is used
  once.
- Each tool's marks join the run's as `tool <server>/<tool>`. A tool marked with all three is refused alone
  (`trifecta`, naming it); one marked `[untrusted, exit]` is refused beside a private mount.
- A host's own policy sets `Resolved.tools` with `ResolvedServer::new(name, url, tools)` and its `secret`, and
  `Resolved.app` for the app's tools, and adds the tools' marks to `Resolved.marks` itself. A `claudeCode` run checks
  them again by the catalog's rules, the reserved `app` and a server or tool given twice included, and refuses a bad
  one with `tool.invalid` before its door starts. A `command` run drops them, unchecked, keeping the marks
  the policy gave, so a policy may answer every spec the same: the door of a `command` run serves no tools and reads no
  tool's secret.

### Stored inputs

A spec's `storedInputs` maps a name in `/in` to a file of an earlier agent run's `/out`
([ADR 0104](../adr/0104-stored-inputs-are-copied-in-by-the-node.md)): `outputs` is that run's `RunEnd.outputs`, and
`path` a file under its `/out`, 1 to 8 names joined by `/` (`result.json`, `data/a.csv`). The node copies it to
`/in/<name>`, mode 644, before the program starts; the bytes never enter actor state. At most 16, each name following
the input rules and not also one of `inputs`. Either harness may use them.

```json
{"harness": {"kind": "command", "argv": ["sh", "-c", "cp /in/prev.json /out/result.json"]},
 "image": "node-agent", "prompt": "Go on",
 "storedInputs": {"prev.json": {"outputs": "agent-3f2a9c1e…", "path": "result.json"}}}
```

- The run checks each before the policy: the key starts with the runs' prefix and holds the run's record
  `/cicada/run.json`, else `input.outputs`; the file is in the key's listing, else `input.missing`. After the policy the
  sizes from the listing add up to at most the run's `inputBytes`, else `input.size`. The bytes pass through the node's
  memory at each create.
- **The record.** Each run writes `/cicada/run.json`, `{"format": 1, "marks": {...}}`, under its outputs key in its
  check step, so a host that lists a run's files sees it. The agent cannot write it: only `/out` is copied out. A run
  without a record cannot have its outputs named. A run that ends `notStarted` before it
  asked for its container (`door`, `pool`), and the cleanup of a run cancelled or failed for good before then, removes
  the record, so such a run's outputs cannot be named either (`input.outputs`). A run whose container was not made
  keeps it, and its end names the key.
- **Marks.** A stored input adds `input <name>` to the run's `private` and `untrusted` marks when the producer's record
  holds them, never to `exit` (a way out the producer had is not a property of its data). The run then applies the
  trifecta rule again. So a run with a private mount that writes a file, and a second run with an open profile that
  reads it, is refused `trifecta` naming `input <name>`. Marks pass along a chain, as each record holds what the run's
  own stored inputs brought.
- **No owner.** Any author the policy lets in may name any run's outputs whose key they were given (`RunEnd.outputs`,
  the prefix and a random id). A host that wants more refuses in its policy.
- A producer's files must still be in the store when the consumer's container is made: a file gone since the check
  (past an `output_retention`) or of another size ends the run `notStarted` (`container`), naming the file. An outside
  document comes as text in `inputs`.

## Running a run

**A program that only starts runs needs no more than that.** On a node with tokens, give it a `worker` token that is
[limited to types](app.md#limit-a-worker-token-to-types), with `calls=factory.agent-run`: it starts a run, waits for it
and cancels it, and reaches neither the containers nor the door. The program that hosts the three types keeps Docker and
the key. The `author` of a `RunRequest` and the stored inputs are what the caller says, so let the catalog allow only
what every caller may do.

A host names its runs with a type of its own that implements `Runs`. It builds `AgentRuns` from its policy, its
container runtime, the containers' settings (whose prefix starts each container's name) and its output store (where
each run's `/out` is kept), and hosts three actor types: `runs.flow()`, the run, `runs.containers()`, its agent
containers, and `runs.door()`, the runs' [doors](#the-runs-door). `with_secrets` gives the
runs their [secret store](#the-secret-store), here Docker's or Kubernetes' secret folder:

<!-- doctest
# fn host(store: cicada::store::Store, config: cicada::agents::CatalogConfig) -> Result<(), Box<dyn std::error::Error>> {
@@21
# let _ = node;
# Ok(())
# }
-->
```rust,no_run
use std::sync::Arc;

use cicada::runtime::ActorSystem;
use cicada::agents::{AgentRuns, Catalog, FolderSecrets, Runs};
use cicada::containers::{ContainerSettings, DockerRuntime, FolderOutputStore};

struct FactoryRuns;

impl Runs for FactoryRuns {
    const TYPE: &'static str = "factory.agent-run";
    const CONTAINER_TYPE: &'static str = "factory.agent-container";
}

let runs = AgentRuns::<FactoryRuns>::new(
    Arc::new(Catalog::new(config)?),
    Arc::new(DockerRuntime::new()),
    ContainerSettings::new("agent-")?,
    Arc::new(FolderOutputStore::new("/var/lib/factory/outputs")),
)
.with_secrets(Arc::new(FolderSecrets::new("/run/secrets")));
let node = ActorSystem::builder(store).host(runs.flow()).host(runs.containers()).host(runs.door());
```

Every node that hosts the run type or the door type needs the secret store: the run reads the key's secret on its own
node, the door's container on the door's. A host that does not host `runs.door()` leaves each run with a door waiting
2 minutes for a door that never ends after its agent. A host of command runs alone needs the door type when a spec
names an egress profile, but no secret store, as a `command` run's door reads no key and gets no tools, whatever the
policy answers; without profiles it may leave both out.

A host with more than one node, or that wants the [transcript](#reading-a-transcript) of a running run stored as it
goes, also runs the archiver of the agent containers' logs as an app task, as for its own container jobs
([archive the logs](containers.md#archive-the-logs)). Call `archiver` before you hand `runs` out, as it takes
`&mut self`:

<!-- doctest
# use std::sync::Arc;
# use cicada::agents::{AgentRuns, RunPolicy, Runs};
# use cicada::containers::{ContainerRuntime, OutputStore};
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# fn app(
#     policy: Arc<dyn RunPolicy>,
#     runtime: Arc<dyn ContainerRuntime>,
#     outputs: Arc<dyn OutputStore>,
# ) -> Result<cicada::app::App, Box<dyn std::error::Error>> {
@@13
# Ok(app)
# }
-->
```rust,no_run
use cicada::app::App;
use cicada::containers::{ArchiveSettings, ContainerSettings};

let mut runs = AgentRuns::<FactoryRuns>::new(policy, runtime, ContainerSettings::new("agent-")?, outputs);
let archiver = runs.archiver(ArchiveSettings::new())?;
let app = App::new()
    .host(runs.flow())
    .host(runs.containers())
    .host(runs.door())
    .task("agent-logs", move |_system, stopping| async move {
        archiver.run(async move { stopping.wait().await }).await;
        Ok(())
    });
```

Without an archiver the container actor still stores the log at the container's end, up to
[its cap](containers.md#the-cap-of-a-stored-log), so a late viewer loses nothing of a log within the cap; only viewers
on other nodes, or past the follow cap, see nothing until the end. Run one archiver per Docker daemon, as for any job.
Both store the logs without the stdout lines that are `delta` events. At the end the cap also counts the `delta` events
that the actor still has to read. With an archiver few are left then, so run one when your agents work long.

`runs.add_containers(ContainerRoutes::new(docker))` puts the agent containers and the doors in the
[list of container jobs over HTTP](containers.md#see-container-jobs-over-http), each with how it ended and where its log
is. Whoever has a `read` or a `worker` token can then read the last lines that an agent printed, which are the end of
its transcript.

A run is a flow run whose input is `RunRequest::new(spec, author)`. Start it with
`FlowRun::<AgentRun<FactoryRuns>>::named(key).start(api, request)`, as in [Test a run](#test-a-run), or from another
flow with [`Step::request_flow`](actors.md#waiting-for-another-run). A run does this, in order:

1. It saves the host's pools and a random container id.
2. It checks the spec: its own check, its [stored inputs](#stored-inputs), the policy, then its own rules of what the
   policy resolved. It saves the answer, so a replay never asks again, and writes its record `/cicada/run.json` under
   its outputs key.
3. With a door (a `claudeCode` run with an LLM section, or a `command` run with an egress profile): it
   reads the key's secret (not for a `command` run) and each MCP server's from the secret store once, without keeping
   them, and saves a random run token, so every replay has the same one. Without a store, without a secret, with an
   empty one, or on the store's error it answers `notStarted` (`door`), naming the secret, before any pool is asked; so
   does a door whose input files are over the 1 MiB of its `/in`.
4. With pools, it takes a permit and a place ([pools and cancel](#pools-and-cancel)).
5. With a door, it creates and starts the door as its child, pinned like the container, and goes on without waiting
   for it to be up.
6. It creates the container as its child, pinned to the place's node when it has one.
7. It waits for the container's end, at most the time limit plus 90 minutes (`END_ROOM`).
8. With a door, it stops the door, waits for its end at most 2 minutes (past them it goes on and logs a warning), and
   reads what the door counted from its `/out/usage.json`.
9. It reads `/out/end.json` and, with an output schema, `/out/result.json` from the output store.
10. It removes the container, then the door, gives back the place and the permit, and answers with a
    [`RunEnd`](#how-a-run-ends).

A run never retries. The caller retries a run, as the [job graph](actors.md#job-graph) can.

**The container.** It runs the image the policy resolved, under the image's `runtime` when it names one, each mount
read-only, the CPU and memory limits, the time limit as its timeout, all capabilities dropped, `no_new_privileges`, at
most 512 processes (`PIDS_LIMIT`) and no init process, as the runner is process 1. Its root file system stays
writable, as `/in`, `/out`, `/work` and `/tmp` are on it. The image's entry point is `cicada-sandbox run`. Before the
container starts, the run writes `/in/run.json` (the runner's `RunFile`), the instructions to `/in/instructions/`, the
skills to `/in/skills/<skill>/`, the inputs to `/in/<name>`, and copies the stored inputs from the output store. At its
end the container actor copies `/out` into the output store ([outputs at the end](containers.md#outputs-at-the-end)),
at most 1000 entries and the limits' `outputBytes`.

**The run's network.** The container is on its run's own network and no other, named after the container
with `-net` (`<prefix><random id>-net`), where the container is `agent` and the run's door is `door`. The
network is `internal` (no route out) and `isolated` (no address on the Docker host, so the host and its published
ports are out of reach), and carries the label `cicada.agent-run` (`RUN_LABEL`) with the run's address. The container
actor makes it before it creates the container and removes it after it, at the run's end and on cancel.

- Agent runs need Docker 28 or later (isolated networks), where the container runtime alone needs 25. On an older
  Docker the run ends `notStarted` with Docker's message.
- Each run in progress holds one bridge network, from its create until its last container is removed at its end, and
  Docker's default address pools give about 30. A run past them ends `notStarted` at once with Docker's "all predefined
  address pools have been fully subnetted" ([operations](../operations.md#containers-and-docker-placement) says how to
  widen them).
- A network left behind (its removal failed `max_errors` times in a row, with a warning naming it) is the operator's:
  `docker network prune --filter label=cicada.agent-run` removes those no container uses.

**The door.** A run's door runs the [door section's](#the-door-section) `image`, as user 10001 whatever the image says,
on the run's network as `door` and on the section's `egressNetwork`, both joined at its create, with its `limits` and
the agent's hardening. Its timeout is the run's time limit plus 90 minutes, as long as the agent may live. Its inputs
are two secret files on a tmpfs at `/in`, owned by 10001: `/in/door.json`, its config with the run token, and
`/in/key`, the real key read from the secret store at each create, so the key is in no state, journal, request or log.
Each of the run's MCP servers with a secret adds `/in/mcp-<server>.key`. A `command` run's door has no `/in/key`.

- Its container is named after the agents' prefix with `door-`: `agent-door-3f2a…` for the agent `agent-3f2a…`, so an
  `OrphanWatch` or a `LogArchiver` of the agents' prefix never takes a door. A host that watches its agents for
  orphans watches the doors with an `OrphanWatch::<DoorContainer<R>>` of the prefix `<prefix>door-`.
- Its settings are the agents' with a stop grace of at least 10 seconds. Its `/out` goes to the output store under its
  own container name (at most 16 entries and 2 MiB), named in the run's end as `doorOutputs`; delete it
  with the agent's `outputs`, or let `output_retention` remove both.
- An operator's own door image needs `/out` writable by uid 10001, `/bin/sh`, `dd` and `chmod` for the secret files,
  and the `door` target's entry point, `cicada-sandbox door --in /in --out /out --listen door:8080`.
- A missing egress network fails the door's create like any runtime error the runtime does not class: it is retried
  until the door ends `failed`. Create the egress network before the first run.
- A node that dies while the door starts costs the run no more than time. Once another node takes the run over, after
  the lease of 30 seconds by default, a door that had not got its files yet is
  [made again](containers.md#a-start-without-its-secret-files). The agent waits for it and goes on.

- The container's name is the prefix and the random id the run saved, never the run's key. So a key used again after a
  delete reads nothing of the old run.
- A run stays until it is deleted: `AgentRun` has no [`Flow::keep`](actors.md#removing-ended-runs). Its `/out` stays
  in the output store until the host deletes it by the `outputs` key of the `RunEnd`, and its door's by `doorOutputs`,
  or the containers' settings have an [`output_retention`](containers.md#retention). A run without an end (cancelled,
  or failed for good) names neither key: only an `output_retention` deletes them, and a run cancelled between its door
  and its container leaves only the door's. After a `noEnd` end, or a door whose end did not come within 2 minutes of
  its stop, the door's container actor may still write under `doorOutputs`: delete later, or rely on
  `output_retention`.
- **An agent can fill the disk.** The limits cover time, CPU, memory and what is copied from `/out`, not what the agent
  writes inside its container: it can write until the disk that holds Docker's data is full. Then every container on
  that Docker fails to write, and so does the node when its database or outputs are on the same disk. There is no
  setting for it, as Docker can limit a container's disk only on some storage drivers. Keep Docker's data on a volume
  of its own on a node for agent runs, and watch it ([operations](../operations.md#the-disk-of-agent-runs)).
- Without pools the container is not pinned. Use one node, or nodes that reach one Docker, as for any container job
  ([containers and Docker placement](../operations.md#containers-and-docker-placement)).
- The policy is asked once, in the run's first steps. A host can also call it when an author saves an automation, so
  the author sees a refusal at once.

### Versions

The three types' version is the host's `Runs::VERSION` (1 by default) plus `AGENTS_VERSION`, Cicada's part. The door's
type is `Runs::DOOR_TYPE`, by default the run's `TYPE` followed by `.door` (`factory.agent-run.door`), joined at compile
time; past 128 bytes it fails to compile, and the host sets its own. `AGENTS_VERSION` is 8. Cicada raises it when the
spec, `RunEnd` or a container's request change, as it raises `FLOW_VERSION` for flows. A host
raises its `VERSION` only for reasons of its own ([the contract of a type](core.md#the-contract-of-a-type)). The flow's
base version is `FLOW_VERSION`, and the containers' `CONTAINER_VERSION`, as for every flow and container job.

## How a run ends

A run answers once with `RunEnd`: flat JSON with the fields its `outcome` needs.

| `outcome` | When | Fields |
| --- | --- | --- |
| `completed` | The runner's `end.json` says `completed`, the container exited 0, and the result passed the node's check | `result`, with an output schema |
| `refused` | The spec's own check or the policy refused it | `refusal` (`rule`, `message`) |
| `notStarted` | The policy could not answer (`policyUnavailable`), the output store could not answer while the run checked its stored inputs or wrote its record (`outputsUnavailable`), the door's secrets could not be read (`door`), a pool gave no permit or place (`pool`), or the container was not made (`container`) | `reason`, `message`; for `container` also `code` when there is one, `kind` and `logTail`; `outputs` for `container` and `outputsUnavailable`, and for `door` or `pool` when the record could not be removed; `doorOutputs` for `container` of a run with a door |
| `timedOut` | The container ran past the time limit | |
| `invalidOutput` | The runner's or the node's check of `/out/result.json` failed | `message` |
| `budgetExceeded` | The run's door refused a request for the budget, and the program then failed or gave no valid result | Every field of the `failed` (`programFailed`) or `invalidOutput` end it replaces but `reason`; `llm` |
| `failed` | See `reason` below | `reason`, `message`, `code`, `kind`, `logTail` |
| `stopped` | The container, or the runner, was stopped | |

The `reason` of a `failed` run is one of these:

- `noEnd`: the container's end did not come within the time limit plus 90 minutes, as when its pinned node died. The
  run sends it `Remove` and gives the pools back.
- `noEndFile`: `/out/end.json` is missing, over 64 KiB or not a runner's end.
- `endMismatch`: `end.json` names an outcome whose exit code is not the container's. The agent wrote it, and the runner
  failed before it could.
- `outputs`: the output store failed three reads, a second apart. The files stay for the caller.
- `badInput`, `programFailed` or `runnerFailed`: the runner's own outcome
  ([outcomes and exit codes](#outcomes-and-exit-codes)).
- `container`: the runtime ended the container; its `kind` says how.
- `door`: the door ended by itself (`exited`, `failed` or `timedOut`, not stopped by the run) and the
  agent ended otherwise than `completed`, `notStarted` or `stopped`. Its `code`, `kind`, `message` (`the run's door
  ended by itself: …`) and `logTail` are the door's; `outputs`, `usage`, `session`, `model`, `lastSeq` and `changes` the
  agent's. A `completed` run stays `completed`, and `noEnd` keeps its reason.

Every run whose container started also has `outputs` (the output store's key of its `/out`) and, from `end.json`,
`usage` (tokens, and the cost when the program reports one), `session` (the agent program's session id; its file is
`/out/session/<session>.jsonl`), `model` and `lastSeq`. A `notStarted` end has `outputs` only when its key
still holds something to delete: the run's record, and for `container` maybe log lines. Delete by it as for a started
run; `outputs` is no sign that a container started, so read the outcome. The files are also
[there over HTTP](#the-files-of-a-run).

Every end of a run with a door, after the run asked for its door, also has `doorOutputs`, the
output store's key of the door's `/out` (`<prefix>door-<id>`, beside `outputs`): its `usage.json` and its stored log.
A run without a door, or one that ended before it asked for its door (`refused`, `notStarted` with
`policyUnavailable`, `outputsUnavailable`, `door` or `pool`), has none. Read the key from `doorOutputs`; do not derive
it from `outputs`.

A run with a door also has what its door counted, read from the door's `/out/usage.json` once the door
ended, also on `noEnd`:

- `llm`: the `requests` per endpoint, the `refusals` per rule (`token`, `path`, `model`, `budget`, `egressHost`,
  `mcpTool`, …), each model's tokens, server-tool requests and cost in nano-dollars, the total `costNanoUsd`, and
  `budgetExceeded`. `usage` is Claude Code's own report; `llm` is the door's, the one the budget bounds. `usage`'s
  tokens and cost both cover the whole run, side requests such as WebSearch's included: the tokens are the
  sum over the models of Claude Code's `modelUsage`. `llm` counts every request. The two can still differ: `llm` also
  counts cut answers, and holds the tokens per model, where `usage` holds one set. A run on an older runner image, or
  with a Claude Code whose result has no `modelUsage`, counts `usage`'s tokens over the main loop only. A `command`
  run's `llm` has no request and cost 0, and keeps the proxy's refusals by rule; such a run cannot end `budgetExceeded`.
- `egress`: `tunnels`, the tunnels the door's proxy opened, and `refusedHosts`, the names it refused by count (at most
  32), so an author sees which hosts the run asked for and its profile lacks. None when the door wrote no `egress`.
- `mcp`: each tool's `calls` and `errors` by `<server>/<tool>`, the app's as `app/<tool>`. `errors` are the door's own
  failures; a server's error answer, or an app tool's error reply, is a call.

```json
"egress": {"tunnels": 1, "refusedHosts": {"elsewhere.example.com": 1, "src.example.com": 2}}
```

When the door's file is missing (as when the door did not end within 2 minutes of its stop), too large, or not a door's
usage, the end has none of the three, and the node logs a warning.

**`countsIncomplete: true` says that these counts may be too low.** The end has it when the door's file is not there or
cannot be read, and when it is not the last that the door wrote, as after a door that was killed. Else the field is left
out. Look at it before you add up what your runs cost: `llm.costNanoUsd` is then the least that the run cost, and
without `llm` you know nothing of it. A run that ended `notStarted` never has it, as its agent did not run. It says
nothing about the run itself, whose outcome and result are as always. A run on a [door image](#build-an-agent-image) of
an earlier version always has it.

**The node checks the result again**, as the agent can write `/out` itself: at most 64 KiB (`MAX_RESULT_BYTES`), no
NUL in a string or key, at most 32 levels deep, and valid against the schema. The run reads `end.json` and
`result.json` only when the output store's listing shows them at most 64 KiB, so an agent cannot make the node read a
large file: a larger `end.json` is `failed` with `noEndFile`, a larger `result.json` `invalidOutput`. A text taken
from `end.json` loses its NUL characters and is cut at 1 KiB.

- `RunOutcome` and `EndReason` are `non_exhaustive`: give a `match` on them a `_` arm.
- `budgetExceeded` replaces only a `failed` (`programFailed`) or `invalidOutput` end, how Claude Code meets the door's
  refusal. A run that completed keeps `completed`, and a run that failed for another cause (out of memory, its door, no
  end) keeps that reason; in both, `llm.budgetExceeded` says the door refused for the budget.
- A caller may retry a `notStarted` run: nothing of it ran.
- A large `/out` can lose `end.json`: the copy keeps Docker's archive order and stops at its limits. The run then
  answers `noEndFile`. For a run that asks for changes the copy keeps 1,002 entries and `outputBytes` plus the patch's
  `maxBytes` plus 64 KiB, and has room for 10,000 folders, so the patch and `end.json` fit whenever the agent's own
  files keep within `outputBytes` and 1,000 entries, and it makes at most 10,000 folders.

### The changes in the answer

A run whose spec asks for `changes` has `changes` in its `RunEnd`, a `RunChanges`
([ADR 0105](../adr/0105-changes-come-back-as-one-patch.md)):

- `base`: the full id of the checked-out commit.
- `patch`, a `PatchState`: `written` (the output store holds `/out/changes/changes.patch` under the run's `outputs`),
  `none` (nothing changed, or the step failed), `tooLarge` (over a quarter of `outputBytes`, not kept) or `lost` (the
  runner wrote it, but the store does not hold it).
- `error`: when the runner's step failed, git's message cut at 1 KiB.

The node takes `changes` only from an end it trusts: the container exited, `end.json` matched its exit code, and the
run ended `completed`, `invalidOutput`, or `failed` with `programFailed`. A stopped, timed-out or otherwise failed run
has none. Apply the patch with `git apply` on a checkout of `base`; it is a binary patch, which `git apply` handles. The
host decides whether and where to apply it, as the agent has no credential that writes.

- `PatchState` is `non_exhaustive`: give a `match` a `_` arm.
- The agent's commits and their messages are not given back: the patch is the folder as it is, committed or not. An
  agent that should explain its change says so in its result.
- An older image whose runner does not know `changes` refuses that field of `run.json`: only a run that asks for changes
  fails there, as `failed` with `badInput`. Rebuild the image before asking.
- [The changes step](#the-changes-step) says what the patch holds.

## Pools and cancel

`AgentRuns::with_permits(Permits::named("agents"))` and `with_placement(Placement::named("dockers"), ["docker"])` make
each run hold a permit and a place while its container lives, and pin the container to the granted node
([ADR 0091](../adr/0091-a-flow-as-the-caller-of-the-pools.md); [permit pool](actors.md#permit-pool),
[placement pool](actors.md#placement-pool)). A run that gets no permit or place answers `notStarted` with the reason
`pool`. It first removes its record, as the last step of its run (`forget`); when the store fails the
remove, the end names the key in `outputs` and the node logs the error. A missing secret (`door`) ends the same way. A
run saves the pools at its start, so a host that restarts with other pools changes no run under way.

A cancel is a flow's [cancel](actors.md#cancelling-a-run): the run ends cancelled, not with a `RunEnd`. Its cleanup
sends the container `Stop` when the container was started and its end had not come, and waits for that end, so the
pools stay held while the container runs. Then it sends `Remove` and gives back the place and the permit. A run with a
door stops it too and waits for its end at most 2 minutes, then removes both; a run cancelled between its door and its
container stops and removes the door alone. The pools stay taken until both are removed. A run cancelled
before it asked for its agent container then removes its record, after the pools are given back; a failed remove is
only logged. A run that asked for it leaves the record with the container's outputs.

The cleanup's wait starts afresh at the cancel, with its own time limit plus 90 minutes. So a container that never ends
after a late cancel holds the pools up to about twice that time from the run's start.

## The run's door

Each Claude Code run has a door, and so has each `command` run with an egress profile: `cicada-sandbox door` in a
container of its own, on the run's network as `door` and on the catalog's egress network
([running a run](#running-a-run)). It is the agent's only way out. It holds the real key and passes the agent's LLM
requests within the run's budget, it is the proxy to the hosts of the run's egress profile, and it serves the run's
tools of MCP servers. Every request but `GET /ready` needs the run token; the token opens only this run's door, and the
door listens only on the run's network. A `command` run without a profile has no door.

The node writes the door's config, `/in/door.json` (format 1), from the run's `ResolvedLlm`, egress profile and tools:
`token`, `upstream` (a path in it is kept), `keyFile` (relative, below `/in`; its trailing whitespace trimmed),
`keyKind` (only `oauthToken`), `budget`, `serverTools`, `betas`, `prices` per model, each with an optional
`above`, written only when the model has a step, `egress` and `mcp`. A bad file, a `keyFile` outside
`/in`, a bad URL or a port in use exit 2 before the door listens, with the cause on stderr; so does a `--listen` name
that does not resolve. A step whose `tokens` is 0 or not below `contextTokens`, or with a price lower than the model's
own, exits 2 too. An older door image that does not know `above` refuses a file with it and exits 2.

A `command` run's door has no LLM part: its `door.json` has only `token` and `egress`, no `upstream`, `keyFile`,
`keyKind`, `budget`, `prices`, `betas` or `serverTools`; there is no `/in/key`, and the run's `secret` step reads no key
secret. The door answers the LLM endpoints with `404`, as any other path, and counts no request. The four fields
`upstream`, `keyFile`, `budget` and `prices` come all together or not at all: a partial set exits 2, naming the missing
ones. An older door image that always wants them refuses a file without them and exits 2.

`--listen` takes an address or a host name with its port: a name is resolved once at start and every address it gives
is bound, so the `door` target's `door:8080` answers only on the network where `door` is the container's alias. Port 0
takes a free port. When the door starts to serve, a line on stderr says where it listens, as in
`cicada-sandbox door: listening on 127.0.0.1:53124`, with a comma and a space between several addresses. The door logs
one line per request on stderr (none for `GET /ready`): method, path, model, status and, for a forwarded request, its
counted tokens and cost; never a body, the token or a key. A value the client chose freely is escaped and cut to 64
characters, so a request cannot write lines into the log.

### What passes to the LLM

- Endpoints: `POST /v1/messages` and `POST /v1/messages/count_tokens`, with no query or `?beta=true`. Any other path or
  method is `404`, and a request without the token `401`.
- The token comes as `x-api-key` or `Authorization: Bearer`; every credential header present must carry it. The
  upstream gets the real key as `x-api-key`, or with `keyKind` `oauthToken` the subscription's token as
  `Authorization: Bearer` and no `x-api-key`; never the run token.
- Headers sent on: `accept`, `anthropic-version` (only `2023-06-01`; another one, or none, is `403`), `user-agent`,
  `x-app`, and one `anthropic-beta` with the betas of every line, each of them in the config's `betas` (else `403`);
  with `oauthToken` the door adds `oauth-2025-04-20` once, and lets a request name it though `betas` does not list it.
  `content-type` is always `application/json`, as the door encodes the body itself. No other header; no redirect is
  followed, and no proxy of the environment is used.
- The body: at most 32 MiB (`413`), a JSON object (else `400`). Then `403` `permission_error`, naming the rule, for a
  top-level field outside the ones Claude Code sends (so `mcp_servers` and `container` are refused), a top-level
  `output_config` that is not an object or holds anything but a string `effort` (Claude Code sends the spec's effort
  there, and `format` or `task_budget` is refused under the rule `field`, naming `output_config`), a model without a
  price, a `/v1/messages` request without a positive integer `max_tokens`, a compaction edit of `context_management`, a
  tool whose `type` is neither absent, `custom`, nor starts with a prefix of `serverTools`, a server tool whose own
  `model` is without a price, a message key other than `role` and `content` (a `system` message may also hold
  `output_config` with only a string `effort`, as Claude Code sends to change the effort mid-conversation; any other
  `output_config` on a message is refused naming it) or a role other than `user`, `assistant` and `system`, and a
  content block, at any depth, whose type or keys the door does not allow. So every server tool's own block, a `url` or
  `file` source and a `file_id` are refused. A tool's schema and a `tool_use`'s `input` may hold any field. The effort's
  level is not checked against a list, as the API checks it: effort changes how many tokens a turn uses, which the door
  counts and `max_tokens` caps, not a token's price.
- The body sent on is the one checked, encoded again: a key given twice reaches the upstream once, with the value
  checked.
- The answer: status and body as the upstream sent them, streamed as they come, with only `content-type`,
  `request-id`, `retry-after` and `x-should-retry`. An upstream not reached, or failing before its headers, is `502`
  `api_error`, which Claude Code retries. Connect timeout 10 seconds, no limit on an answer.

The lists of allowed fields and block keys follow the API reference with the betas the pinned Claude Code sends; a key
that is new fails with its name. The door checks the upstream's certificates against the platform's roots.

### The budget

The door counts each answer to `POST /v1/messages` to its end, whether its client stays or not, by its last `usage`.
Per model: input, output, 5-minute and 1-hour cache-write and cache-read tokens, and server-tool requests, priced by
the request's `model`, at the step's prices when the answer's prompt, its input, cache-write and cache-read tokens
together, is above the model's `above.tokens`; a server-tool request always at the model's own
`serverToolRequest`; a cache write the usage does not split is priced at the 1-hour rate. Each counter's cost is
rounded up to whole nano-dollars.

- **A started request counts**: a message request is in the count, and in `usage.json`, from the moment it starts, not
  only once its answer ends. Until its answer reports its input, it counts one input token per 4 bytes of its body, at
  the input price: inline base64 data, such as an image, is left out, and it is at most the model's `contextTokens`.
  When the answer ends, what it reported replaces this. If the door is killed, as when it runs out of memory, the
  requests under way stay counted at this value; their output is not in it, so the count can then be below the bill.
- **Free**: token counting (never refused for the budget either), an upstream the door cannot connect to, an answer
  whose status is not 2xx (such as a 529), and an SSE `error` before `message_start`.
- **A cut**: any other failure after the request went out, such as a reset or a time-out, an SSE `error` after
  `message_start` (so each mid-stream `overloaded_error`, which Claude Code may retry), or an answer still under way 5
  seconds after the door's stop. A cut counts the request's `max_tokens` as output (at most the model's
  `contextTokens`) and the last input counters it saw, or, when none came, the model's `contextTokens` as 1-hour cache
  writes; on a model whose context window is above its step, at the step's prices, the worst case. With a context of a
  million tokens and a `max_tokens` of 128,000, at $8 per million 1-hour cache-write tokens and $20 per million output
  tokens, a cut costs $8 + $2.56 = $10.56; network errors alone can end a small budget. On `claude-haiku-5-5` of the
  example, at its step's $1 and $2.50 per million, a cut costs $1 + $0.32 = $1.32.
- **Places**: at most 8 requests under way at once, token counting included; more wait for a place. A request takes its
  place before the door reads its body, so the bodies of the requests that wait take no memory. It holds the place until
  its answer is read to its end and counted, so a client that hangs up neither escapes the count nor frees a place.
- **The budget**: before a message request goes out, the cost so far is compared with the budget: every counted
  answer, and each request under way at its last input, or at what it started at while its answer reported none, at
  the step's prices when its prompt is above the step. Once it reaches it, the request is refused with `403`
  `permission_error` "the run's budget is spent", which Claude Code does not retry, and `budgetExceeded` turns true.
  The budget never cuts an answer under way, so the cost can pass it by the output of each answer in flight: at worst
  8 cuts' cost ($84.48 at the rates above), more with server tools.
- **An upper bound**: while the run uses no server tool, the count of a door that was not killed is not lower than the
  bill. With server tools it is an estimate that can be low: a server-tool loop's `iterations` may run on another
  model and are priced at the request's. An answer with `iterations` is held against the step by their sum, which can
  only count high.

The door writes `/out/usage.json`, its `DoorUsage` (format 1), empty before `GET /ready` answers, after each message
request that starts, each counted answer and each refusal, and at its end, each time whole through a temporary file and
a rename; the run reads it into its end's `llm`, `egress` and `mcp` ([how a run ends](#how-a-run-ends)). It holds
`requests` per endpoint, `refusals` per rule, `models` with each model's counters and `costNanoUsd`, the total
`costNanoUsd`, `budgetExceeded`, and the `egress` and `mcp` counts. The last one that it writes also says
`complete`; without that, the run's end says [`countsIncomplete`](#how-a-run-ends). On SIGTERM no request starts any
more: the door closes its idle connections, a request that waits for a place, or whose body ends only then, answers
`503` "the door is stopping", and the door waits up to 5 seconds for the answers under way, counts each still under way
as a cut, writes the usage and exits 0. It exits 2 before it is ready (an `/out` it cannot write included), 1 when the
last `usage.json` cannot be written, and 6 otherwise.

### Egress through the door

On the same listener the door is an HTTP `CONNECT` proxy for the hosts of the run's [egress
profile](#egress-profiles-and-marks), by name and port, without breaking TLS: it never reads a tunnel's bytes. The
runner sets `HTTPS_PROXY`, `HTTP_PROXY` and their lowercase names to `http://run:<token>@door:8080`, over an image's
own value, so the token goes as the password of `Proxy-Authorization: Basic`, which curl, git, npm, pip and Node's
proxy agents send. It sets `NO_PROXY` and `no_proxy` both to one list: the image's own entries of both, `localhost`,
`127.0.0.1`, `::1` and the door's host. So Claude Code's own calls to the door, and calls to servers the agent runs
itself, go straight, and every other request goes through the proxy.

- A tool reaches a listed host only if it honours these variables and asks for a tunnel, as most HTTP clients do for
  `https` URLs. A tool that ignores them, or connects to an IP address, gets no route out, as the run's network is
  internal. Node's built-in `fetch` ignores `HTTPS_PROXY` unless `NODE_USE_ENV_PROXY=1` is set: an image whose own
  Node tools fetch with it sets that variable itself. Claude Code's WebFetch honours the proxy.
- The door resolves each name itself, as absolute (so the container's search domains are never tried), and connects
  only to the addresses it checked: global ones by IANA's special-purpose registries, and RFC 1918, `100.64.0.0/10` and
  `fc00::/7` only for an entry with `private`.
- Answers: `407` without the token or with another (`egressToken`); `403` for an IP address or a name and port the
  profile does not list (`egressHost`), a listed name with only private addresses and no `private` on its entry
  (`egressPrivate`), and plain HTTP through the proxy (`egressPlainHttp`: use `https`); `503` past 64 tunnels at once
  (`egressBusy`); `502` for a name that does not resolve and `504` when none of its first 3 allowed addresses answers,
  each within 10 seconds, neither counted. A refusal's message says why, such as `the door refuses:
  registry.example.com:443 is not a host the run may reach`; its rule is counted in `llm.refusals`, and the name in
  `egress.refusedHosts`.
- Tunnels are not priced and do not count against the budget; the stop cuts those still open after its 5 seconds.
- WebFetch's preflight is off in every Claude Code run: it would ask `api.anthropic.com`, which no profile may list.
- No credentials for these hosts are passed to the agent or added by the door.

### Tools through the door

The door also serves MCP over streamable HTTP at `/mcp` for the run's tools of [MCP
servers](#mcp-servers-and-the-apps-tools), the app's included. The runner adds it to Claude Code's MCP config as the
server `door`, beside `cicada`, with the run token as bearer, so Claude Code sees each tool as
`mcp__door__<server>__<tool>` (the door lists it as `<server>__<tool>`, with the server's own definition). Claude Code
defers MCP tools behind its tool search, and waits for the door's list before its first turn.

- `tools/list` holds only the run's tools. The servers are asked once per run, all at once within 30 seconds, and each
  list is kept: a tool the server does not offer, or a server that does not answer in time, is missing without an
  error, and the door's log says why. A tool a server adds during a run is not seen.
- A `tools/call` goes to its server under the server's own name, with the credential as `Authorization: Bearer` (none
  for a server without a secret), and the server's result or error comes back as it came. The door keeps one MCP
  session per server, opened again once when the server answers `404` to it, and runs at most 8 calls at once.
- A call the door could not complete comes back as a tool error whose text begins `the door could not call`: an
  unreachable server, a redirect (never followed), an answer over 4 MiB, or a call over 120 seconds. Its text never
  holds the server's URL, as some providers put a key in its path. A call still under way when the stop's 5 seconds
  end counts as an error.
- A call of a tool outside the run's list is refused (`mcpTool`), and a request without the run token (`mcpToken`);
  both are counted in `llm.refusals`. The end's `mcp` counts each tool's calls and the door's own errors.
- The door answers JSON only and keeps no session of its own. A request whose `MCP-Protocol-Version` it does not speak
  is answered by its method; the pinned Claude Code's first request, `server/discover`, gets `-32601` and goes on to
  `initialize`.
- The LLM endpoint still refuses `mcp_servers` in a message request: Claude Code reaches `/mcp` directly.

## The app's own tools

An app offers its agents tools of its own with a `ToolProvider`: `tools()` lists each `ToolDef` (a name of
1 to 64 of `A-Z a-z 0-9 _ -`, a description and an input schema), and `call` runs one, given a `ToolCall` with the
run's address, the tool's name and its input, the agent's `arguments` unchecked against the schema. A value is the
tool's answer; a `ToolError` reaches the agent as the tool's error, with its text. The provider runs on the app's node,
behind the door: the agent sees only the tools' definitions and their answers. From the rustdoc example of
`ToolProvider`:

<!-- doctest
@@23
# let _ = Orders;
-->
```rust
use async_trait::async_trait;
use cicada::agents::{ToolCall, ToolDef, ToolError, ToolProvider};
use serde_json::{Value, json};

/// Looks up an order of the app's.
struct Orders;

#[async_trait]
impl ToolProvider for Orders {
    fn tools(&self) -> Vec<ToolDef> {
        let schema = json!({"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]});
        vec![ToolDef::new("lookup", "The order of an id", schema).expect("a good name")]
    }

    async fn call(&self, call: ToolCall) -> Result<Value, ToolError> {
        match call.input.get("id").and_then(Value::as_str) {
            Some(id) => Ok(json!({"id": id, "state": "shipped", "askedBy": call.run.to_string()})),
            None => Err(ToolError::new("lookup needs an id")),
        }
    }
}

assert!(ToolDef::new("look up", "", json!({"type": "object"})).is_err(), "a space is not in a name");
```

`runs.tools_router(provider, secret)` serves the provider's tools as MCP over HTTP to each run's door, as the server
`app` that the catalog's [`[app]` section](#mcp-servers-and-the-apps-tools) names. A provider that needs the actors is
built in `App::http`'s closure, which hands it the system. Merge the router outside the host's own sign-in layer, as
the door cannot sign in to it:

<!-- doctest
# use std::sync::Arc;
# use async_trait::async_trait;
# use cicada::ActorSystem;
# use cicada::agents::{AgentRuns, FolderSecrets, RunPolicy, Runs, ToolCall, ToolDef, ToolError, ToolProvider};
# use cicada::containers::{ContainerRuntime, OutputStore};
# use serde_json::Value;
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# struct Orders(ActorSystem);
# impl Orders { fn new(system: ActorSystem) -> Self { Orders(system) } }
# #[async_trait]
# impl ToolProvider for Orders {
#     fn tools(&self) -> Vec<ToolDef> { Vec::new() }
#     async fn call(&self, _: ToolCall) -> Result<Value, ToolError> { Ok(Value::Null) }
# }
# fn app(
#     policy: Arc<dyn RunPolicy>,
#     runtime: Arc<dyn ContainerRuntime>,
#     outputs: Arc<dyn OutputStore>,
# ) -> Result<cicada::app::App, Box<dyn std::error::Error>> {
@@12
# Ok(app)
# }
-->
```rust,no_run
use cicada::app::App;
use cicada::containers::ContainerSettings;

let runs = AgentRuns::<FactoryRuns>::new(policy, runtime, ContainerSettings::new("agent-")?, outputs)
    .with_secrets(Arc::new(FolderSecrets::new("/run/secrets")));
let app = App::new()
    .host(runs.flow())
    .host(runs.containers())
    .host(runs.door())
    .http(move |router, system| {
        router.merge(runs.tools_router(Arc::new(Orders::new(system.clone())), "app-tools"))
    });
```

- **The secret is the route's auth.** Give `AgentRuns::with_secrets` a store first, and put in it a secret of at least
  32 characters under the name given to `tools_router` and to the catalog's `[app]`, such as `openssl rand -hex 32` in
  a file of `FolderSecrets`. The route reads it at each request and trims it at both ends, so a file ending in a newline
  works, and a changed file counts at the next request. A missing or wrong bearer is `401`.
- Whoever holds the secret can call any of the provider's tools as any run, by naming the run in the path; the route
  does not look the run up. Give it only to the nodes that host the runs and the doors.
- A store that fails, has no such secret, or holds one under 32 characters gives `503` and an error in the node's log
  naming the cause, never the value, at most once a minute. Without `with_secrets` every request is `503`, logged once
  when the router is built.
- Name the same secret in the catalog and in `tools_router`: when they differ, the door's list of `app` gets `401`, the
  door leaves `app` out and logs it, and the run goes on without the app's tools.
- **A call may arrive twice**: the door gives each call 120 seconds, and the agent may ask again while the first still
  runs. Keep each tool safe to repeat, for instance by naming what it changes after the run and its input.
- The wire, for a reader who calls the route itself: `POST /agent-runs/<type>/<key>/mcp`, MCP `2025-06-18` and
  `2025-03-26`, JSON only, no session; `tools/list` gives all of the provider's tools (the door lists only the run's);
  an unknown tool is JSON-RPC `-32602`, another method `-32601`, `GET` `405`, a body over 4 MiB `413`. A key the run
  type refuses (not UTF-8 once decoded, empty, `.` or `..`) is `404`.

### An actor as a tool

Instead of a `ToolProvider` of its own, a host can give `tools_router` an `ActorTools`, whose tools are messages to
actors. Each tool has a definition, a time limit of 1 to 110 seconds (below the door's 120), and a closure that builds
the target's message from the call and the reply route it is given, or a `ToolError` that the agent gets as it is.
The target answers through that route with `ToolReply::Result { value }` or `ToolReply::Error { message }`, as the
order desk's handler of the rustdoc example of `ActorTools` does: `reply.send(turn, &ToolReply::Result { value })`.
Host the inbox type on every node that runs turns, `.host(ActorTools::inbox())`:

<!-- doctest
# use std::sync::Arc;
# use cicada::prelude::*;
# use cicada::agents::{AgentRuns, FolderSecrets, RunPolicy, Runs};
# use cicada::containers::{ContainerRuntime, OutputStore};
# use serde::{Deserialize, Serialize};
# use serde_json::Value;
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# #[derive(Clone, Serialize, Deserialize)]
# struct OrderDesk(String);
# impl ActorRef for OrderDesk {
#     const TYPE: &'static str = "shop.order-desk";
#     type Message = DeskMsg;
# }
# #[derive(Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum DeskMsg {
#     Lookup { input: Value, reply: cicada::actors::ReplyRoute<cicada::agents::ToolReply> },
# }
# fn app(
#     policy: Arc<dyn RunPolicy>,
#     runtime: Arc<dyn ContainerRuntime>,
#     outputs: Arc<dyn OutputStore>,
# ) -> Result<cicada::app::App, Box<dyn std::error::Error>> {
# let settings = cicada::containers::ContainerSettings::new("agent-")?;
# let runs = AgentRuns::<FactoryRuns>::new(policy, runtime, settings, outputs)
#     .with_secrets(Arc::new(FolderSecrets::new("/run/secrets")));
@@22
# Ok(app)
# }
-->
```rust,no_run
use std::time::Duration;

use cicada::actors::ReplyRoute;
use cicada::agents::{ActorTools, ToolCall, ToolDef, ToolReply};
use cicada::app::App;
use serde_json::json;

let app = App::new()
    .host(runs.flow())
    .host(runs.containers())
    .host(runs.door())
    .host(ActorTools::inbox())
    .http(move |router, system| {
        let schema = json!({"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]});
        let lookup = ToolDef::new("lookup", "Looks up an order", schema).expect("a good name");
        let tools = ActorTools::new(system.clone())
            .tool(lookup, Duration::from_secs(30), |call: &ToolCall, reply: ReplyRoute<ToolReply>| {
                Ok((OrderDesk("desk".into()), DeskMsg::Lookup { input: call.input.clone(), reply }))
            })
            .expect("a limit of 1 to 110 seconds and a new name");
        router.merge(runs.tools_router(Arc::new(tools), "app-tools"))
    });
```

Each call creates an inbox, `cicada.tool-inbox/<random key>` (`ToolInboxActor`, its contract in
[the reference](../reference/contracts/cicada.tool-inbox.json)), sends it `expire` delayed by the limit and ten
minutes, then sends the target its message, and reads the inbox every 200 ms. The first reply is the answer; no reply
within the limit is the tool error `no answer came within 30 seconds` (the limit in seconds).

- Without `.host(ActorTools::inbox())` every call is a tool error (`could not create its inbox`), with the cause in the
  node's log.
- A target in a program of its own, a worker with a token [limited to types](app.md#limit-a-worker-token-to-types),
  needs `calls=cicada.tool-inbox` to answer.
- The inbox keeps its first reply, ignores later ones, and stops itself at `expire`. A reply after that is a send to an
  absent actor, which fails the replying turn: a target whose reply may come that late, or whose work must stand when
  the reply fails, commits its work and replies from a turn of its own (a message to itself).
- A call may arrive twice, with a second message and a second inbox while the first may still run. Keep the target's
  effect safe to repeat, for example by a key the input carries; `ToolCall.run` comes along for that.
- A target's error reply counts in the run's end as a call of the tool, not among its `errors`, which are the door's own
  failures.
- When the door's connection closes during a call, the call stops: nothing more is sent to the target,
  and the inbox stops itself at its expiry. Only a node that stops or crashes between creating the inbox and sending
  its `expire` leaves an inbox for good; an operator can delete such a `cicada.tool-inbox/<key>` by hand.

The errors a call of an actor tool can answer (`lookup` stands for the tool's name). Agents never see the store's or
runtime's error text; the node's log has the cause.

- The target's own error reply, with its text, such as `no such order`.
- Whatever `ToolError` the tool's closure returns, as it is; nothing is sent.
- `the app has no tool "other"`, for a name the provider does not have.
- `no answer came within 30 seconds` (the tool's limit): the inbox was read and had no reply in time.
- `the tool lookup could not read its call's inbox; see the node's log`: the limit passed while the last
  read of the inbox failed (the store failed, or the inbox's state did not decode). The target may have answered.
- `the tool lookup could not create its inbox; see the node's log`: the create failed, or the setup task panicked.
- `the tool lookup could not start its call; see the node's log`: the inbox's `expire` could not be sent, so the inbox
  was deleted.
- `the tool lookup could not send its message to shop.order-desk/desk; see the node's log`: the send to the target
  failed.
- `the tool lookup lost its call's inbox; see the node's log`: the inbox was gone before its reply.

## Reading a transcript

`runs.transcript(&system, key, from_seq)` gives a run's events from `from_seq` on
([ADR 0103](../adr/0103-transcripts-are-the-archived-container-log.md)): each `seq` once and in order, each a
`TranscriptLine { seq, line }` with the line exactly as the agent container wrote it, so a newer image's fields
survive. It is `None` for an absent run. This loop is from `a_viewer_on_the_runs_node_follows_the_container` in
[`tests/transcript.rs`](../../crates/cicada-agents/tests/transcript.rs):

<!-- doctest
# use cicada::ActorSystem;
# use cicada::agents::{AgentRuns, Runs};
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# async fn view(runs: &AgentRuns<FactoryRuns>, system: ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
@@7
# Ok(())
# }
-->
```rust,no_run
use futures::StreamExt;

let Some(mut transcript) = runs.transcript(&system, "r1", 1).await? else { return Ok(()) }; // an absent run
while let Some(item) = transcript.next().await {
    let line = item?; // a TranscriptError is the stream's last item
    println!("{} {}", line.seq, line.line);
}
```

Where the events come from:

- **After the end** (the run is `done`, `cancelled` or `failed`): `/out/transcript.jsonl` from the output store, every
  stored event whole. When that file is missing (the copy skipped it, the run ended `noEnd` or `notStarted`, or
  `output_retention` removed the outputs), the stored log. Then the stream ends.
- **After the end, with a file over 32 MiB** (`MAX_TRANSCRIPT_BYTES`): the stored log too. The agent can write the
  file, so the node does not load one of any size. `transcript.oversized_file()` then gives the file's size in bytes;
  ask at the end of the stream, as it is `None` until the reader came to the file. In the stored log a long event is
  cut. The whole file stays in the output store.
- **On a node whose container runtime has the run's container**, whatever node the run is pinned to: the stored lines up
  to the store's cursor, then a follow of the container from that cursor. An event comes well under a second after the
  agent writes it, but for the first ones of a run, which can take up to 2 seconds, and `delta` events come too.
- **On another node**: the stored lines, then the store again every interval (the [archiver's](#running-a-run), 2 s by
  default). An event comes within about two intervals: the archiver's, then the reader's.
- **Before the container exists** (the check, the permit, the place): the reader looks again every interval. A run that
  ended without a container (refused, not started) gives an empty stream.

A viewer that connects again passes the last `seq` it got plus one.

- `delta` events are never stored: only a live viewer on a node that has the container sees them. An older stored log
  can hold them, and stderr lines; the reader never gives those from the store.
- A line on stdout may be cut (`cut: true`, the runner's 15 KiB line cap). A live viewer gets it cut; only a reader that
  starts after the end gets the whole event from `/out/transcript.jsonl`.
- That file is read part by part, so many readers of it take little memory, also those that stop reading. An output store
  of your own has to give the file in parts for this, with [`open_file`](containers.md#keep-outputs): its default holds
  the whole file for each reader. A read that breaks off starts again, and no event comes twice.
- Each reader of an ended run keeps a file open while it reads, or a connection to the object store. Set the node's
  limit of open files (`ulimit -n`) above the number of readers you expect, with room for the rest of the node. On an
  object store, a viewer that takes minutes makes the node read parts of the file again.
- The reader looks only at the `seq` and `kind` of a line. The rest is as the agent wrote it, at any size and depth
  within the file's cap: a viewer that parses a line handles one that does not parse.
- At most 32 follows at once per `AgentRuns` (`MAX_FOLLOWS`): a viewer past them asks the container for new lines
  at each interval, and so does one whose runtime cannot follow a log. Each follow holds a Docker log stream while it
  watches. A log that the runtime cannot read at all (`Unsupported`, such as Docker's log driver `none`) is read as on
  another node.
- An `Unavailable` of the output store, a `DaemonUnavailable` of the runtime, an unavailable actors' store or a broken
  follow is tried again after 1 s, doubling to 30 s. The sixth in a row, and any other error at once, is the stream's
  last item; the viewer then reads again from its last `seq`. The count starts again with a new line, or with a look
  without an error where the container is not followed, so separate hiccups on a quiet run add up. The call itself fails
  only when the first read of the run fails or the key is not valid.
- The runtime has to answer on the node that the run is pinned to, and on every node for a run without a pin. Another
  node whose runtime does not answer reads the output store.
- A run that timed out may show `done` before the last of its log is stored. A viewer then gets the stored log without
  its tail, and reads it whole when it connects again.
- The stored log stops at [its cap](containers.md#the-cap-of-a-stored-log), 100,000 lines or 64 MiB by default. A viewer
  on another node misses the later events. After the end `/out/transcript.jsonl` has them all, unless it is missing
  or over its 32 MiB. `transcript.is_cut()` says at the end of the stream whether events are known to be missing.
- Do not read the stream inside an actor turn: it waits as long as the run works.

## A run over HTTP

A program of any language follows a run, reads the files that it left and stops it, on any node of the store. The start
and the end of a run are those of [every flow](http.md#flow-runs-over-http), at `/flows/{type}/{key}`.

| Route | What it does |
| --- | --- |
| `GET /agent-runs/{type}/{key}/transcript?from=` | [The transcript](#the-transcript-as-a-stream) as Server-Sent Events, also while the run goes on |
| `GET /agent-runs/{type}/{key}/files` | [The files](#the-files-of-a-run) that the run left in `/out` |
| `GET /agent-runs/{type}/{key}/files/content?path=` | One of these files |
| `POST /agent-runs/{type}/{key}/stop` | [Stops the agent](#stop-a-run) |

[The stock server](server.md#run-agents) always has them. In a host of your own, add them with `App::routes`:

<!-- doctest
# use std::sync::Arc;
# use cicada::agents::{AgentRuns, RunPolicy, Runs};
# use cicada::containers::{ContainerRuntime, OutputStore};
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# fn app(
#     policy: Arc<dyn RunPolicy>,
#     runtime: Arc<dyn ContainerRuntime>,
#     outputs: Arc<dyn OutputStore>,
# ) -> Result<cicada::app::App, Box<dyn std::error::Error>> {
@@14
# Ok(app)
# }
-->
```rust,no_run
use cicada::app::App;
use cicada::containers::{ArchiveSettings, ContainerSettings};

let mut runs = AgentRuns::<FactoryRuns>::new(policy, runtime, ContainerSettings::new("agent-")?, outputs);
let archiver = runs.archiver(ArchiveSettings::new())?; // first: the routes copy its interval
let app = App::new()
    .host(runs.flow())
    .host(runs.containers())
    .host(runs.door())
    .task("agent-logs", move |_system, stopping| async move {
        archiver.run(async move { stopping.wait().await }).await;
        Ok(())
    })
    .routes(move |system| runs.routes(system));
```

**With the runs on another machine**, the node that has the routes hosts none of the types. It has no catalog and no
container runtime, but it needs the output store that the runner writes to:

<!-- doctest
# use std::sync::Arc;
# use cicada::agents::Runs;
# use cicada::app::App;
# use cicada::containers::OutputStore;
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# fn node(app: App, outputs: Arc<dyn OutputStore>) -> Result<App, Box<dyn std::error::Error>> {
@@5
# Ok(app)
# }
-->
```rust,no_run
use cicada::agents::AgentRunRoutes;
use cicada::containers::ContainerSettings;

let routes = AgentRunRoutes::new().runs_elsewhere::<FactoryRuns>(&ContainerSettings::new("agent-")?, Some(outputs));
let app = app.routes(move |system| routes.build(system));
```

Such an `App` hosts a type of its own, such as `TopicActor`, as it has no `serve` without one, and adds
[`flow_routes`](http.md#flow-runs-over-http) to start a run and read its end. Give the routes the prefix of the runner
too. Several types go into one `AgentRunRoutes`, each with `runs` or `runs_elsewhere`.

**The tokens.** The three reads take a `read` or a `worker` token, and the stop a `worker` or an `operator` token. A
`worker` token that is [limited to types](app.md#limit-a-worker-token-to-types) reaches the runs of a type that it calls
and that another program hosts. It reads and stops every run of that type whose key it knows. A transcript and the files
hold the agent's work and the answers of its tools.

**The errors.** `404` `no-such-type` is a type whose runs this node does not serve, and `404` `no-such-instance` a run
that is not there. `503` `output-store-unavailable` says that the output store does not answer, or that this node has
none. The key is percent-encoded once, as on `/actors/{type}/{key}`: the run `team/r1` is
`/agent-runs/factory.agent-run/team%2Fr1/files`.

### The transcript as a stream

**How late it is.** A node that hosts the containers of the runs follows them itself: an event comes well under a second
after the agent wrote it, and `delta` events come too. The first events of a run can take up to 2 seconds. Any other
node reads the stored log. An event then comes within about two intervals of the archiver, about 4 seconds by default,
and no `delta` comes. [Reading a transcript](#reading-a-transcript) has the rest.

**The wire.**

- Each event: `id: <seq>`, `event: event`, and as `data` the event's JSON line as the agent container wrote it, in
  `seq` order.
- The start: `?from=<seq>`, 1 without it. A `Last-Event-ID` header, which `EventSource` sends when it connects again,
  wins: the stream starts after it.
- A transcript file over 32 MiB: one `event: notice` with `{"message": "…"}` and no `id`, then the events of the stored
  log. The message says that the file was too large and gives its size; it is for people and may change.
- At the transcript's end: `event: end` with `data: {}`, and the response ends. A page closes its `EventSource` on it.
- **An end with `data: {"cut": true}` says that events are missing.** The run left no transcript file that the node can
  read, and its stored log stopped at [the cap](containers.md#the-cap-of-a-stored-log) or before the last event. Or the
  outputs of the run were removed, or this node does not read the output store of the runner. To connect again to the
  same node gives no more.
- **With `{}` no event is known to be missing.** When the container of a run was lost, the last event can be missing and
  `end` does not show it. The [`RunEnd`](#how-a-run-ends) then says `failed` with the reason `container`.
- The reader's error: `event: failed` with `{"message": "…"}` (not `error`, which `EventSource` fires itself), and the
  response ends; `EventSource` connects again from its last `id`. The message names only the kind of
  failure, never the error's own text, which could name a bucket, a path or a database's error: `the output store
  failed`, `the container runtime failed`, `the follow of the container's log failed`, `the actors' store failed` or
  `the run could not be read`, each followed by `; see the node's log`. The node logs the error with the run type
  (`runs`) and the run's address (`run`), once per `failed` event: a warning when the actors' store is unavailable, an
  error otherwise. The messages are for people and may change: a page shows them and does not match on them. A page
  whose stream keeps failing connects again about every 3 seconds, so a lasting failure logs about that often per
  open page. A host's own route that calls `transcript` gets the full `TranscriptError` and decides what to show. A failed lookup of the run in the actors' store, such
  as an unavailable store, is a `200` with that one event, so `EventSource` connects again rather than give up on a
  `5xx`.
- Before the stream: a key that is not valid, and a `from` or `Last-Event-ID` that is not a whole number, are `400`
  `bad-request`.
- A `: keep-alive` comment each 15 seconds without output; `Cache-Control: no-cache` and `X-Accel-Buffering: no`, as
  on `GET /changes` ([streams and proxies](../operations.md#streams-and-proxies)).

**A page in a browser.** `EventSource` sends no `Authorization` header. Read the stream with `fetch` and a token, or let
the page ask your own server, which has the token and the login of your users. A host in Rust can also merge the routes
under a login of its own, in `App::http`: `Router::from(runs.routes(system.clone())).route_layer(…)`. `App::tokens` does
not cover what you merge there, so that layer must refuse who is not signed in.

```js
const source = new EventSource(`/agent-runs/factory.agent-run/${encodeURIComponent(key)}/transcript`);
source.addEventListener("event", (e) => show(JSON.parse(e.data)));   // e.lastEventId is the seq
source.addEventListener("notice", (e) => note(JSON.parse(e.data).message));   // the events are from the stored log
source.addEventListener("end", (e) => {
  source.close();
  if (JSON.parse(e.data).cut) note("Events of this run are missing.");
});
source.addEventListener("failed", (e) => note(JSON.parse(e.data).message));   // EventSource connects again
```

- A page that ignores `end` connects again every few seconds (a browser's own delay) and reads the whole transcript
  file each time.
- Event text comes from the agent (tool answers, web pages): show it as plain text, never as HTML.
- The routes share the cap of 32 follows with `transcript` on the same `AgentRuns`: a viewer past it reads the store,
  more slowly, and the route says nothing of it. A response that ends drops its reader and frees its follow; a client
  that goes away frees it at the next write that fails, within about 15 seconds.
- The stop of a node ends its open streams without `end`: connect again, to another node or after the start.

### The files of a run

`GET …/files` lists what the agent left in `/out`, with sizes: `{"items": [{"path": "report.json", "size": 11}],
"complete": true}`. They are stored when the agent ends, and `complete` says that the run has ended, so no more come.
`GET …/files/content?path=report.json` gives one:

```sh
curl -OJ "http://127.0.0.1:8080/agent-runs/factory.agent-run/scan-42/files/content?path=report.json" \
  -H "authorization: Bearer $TOKEN"
```

- **A path is one below `/out`**, as the list has it. An absolute path, one with `..` and one with a control character
  are `400`. A file that is not there is `404` `no-such-file`.
- **Every file is an attachment**, with the headers of [the files of a job](containers.md#download-the-files-of-a-job).
  An agent wrote it, so do not show it in a page as HTML.
- **They go when the output store removes them for their age.** The list is then empty.

### Stop a run

`POST …/stop` tells the run's container to stop. The agent gets SIGTERM, and [the runner](#stopping-a-run) keeps its
session. The run then ends as always: `done`, with a `RunEnd` whose outcome is `stopped`, with its files and what it
cost. The answer is `204` at once; wait for the end at `GET /flows/{type}/{key}?wait=60s`.

- **While the image of the agent is pulled** the stop waits for the pull. The agent then does not start, and its
  container is removed. The run ends `stopped`, without files. A cancel does the same. When the image cannot be pulled,
  the run ends `notStarted`, as without a stop.
- **While the image of the door is pulled** the run ends `stopped` too, also when that pull fails.
- **Before the run has asked for its container** there is nothing to stop: `409` `agent-run-not-started`. The run waits
  for a permit, a place or a runner. Try again, or cancel it.
- **After the end it changes nothing**, and is `204` too.
- **A [cancel](#pools-and-cancel)** also works before the run has a container, at `POST /flows/{type}/{key}/cancel`. It
  ends the run `cancelled`, without a `RunEnd`. Stop a run when you want what it has so far; cancel it when you want
  nothing.

## Build an agent image

A run's image needs `cicada-sandbox run` as its entry point, a user that is not root with a home folder (Git and
Claude Code write under `$HOME`), and `/work` and `/out` owned by that user. `images/agent/Dockerfile` has two ready
images, the door's image and the binary alone. Build them from the repository root:

```sh
docker build --target command -f images/agent/Dockerfile -t agent-command .       # Debian, git
docker build --target claude-code -f images/agent/Dockerfile -t agent-claude .    # Node, git, Claude Code 2.1.346
docker build --target sandbox -f images/agent/Dockerfile -t cicada-sandbox .      # the binary alone, FROM scratch
docker build --target door -f images/agent/Dockerfile -t cicada-door .            # the run's door, on Alpine
```

The `door` target runs `cicada-sandbox door` as user 10001, with CA certificates to check the upstream,
and the shell, `dd` and `chmod` that secret files need. It reads `/in/door.json` and its key files, writes
`/out/usage.json`, and listens on `door:8080`, so the run token works on the run's network only; started where `door`
does not resolve, it exits 2. Name it in the catalog's [door section](#the-door-section). Rebuild the door and agent
images together at each release: a door older than the node's config refuses a `door.json` it does not know and exits
2, and an older runner misses what the node asks of it ([upgrading](../how-to/upgrading.md)).

To make your own image, build the `sandbox` target from a release tag, without a checkout:

```sh
docker build --target sandbox -t cicada-sandbox:0.43.0 -f images/agent/Dockerfile \
  https://github.com/helico-tech/cicada.rs.git#v0.43.0
```

Then copy the binary in, with the user, folders and entry point of the `command` target:

```dockerfile
FROM debian:trixie-slim
COPY --from=cicada-sandbox:0.43.0 /usr/local/bin/cicada-sandbox /usr/local/bin/
# git: the runner checks the run's commit out with it, and builds the run's changes, ignoring the image's git config.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --user-group --create-home --home-dir /home/agent agent \
 && mkdir -p /work /out && chown agent:agent /work /out
USER agent
WORKDIR /work
ENTRYPOINT ["/usr/local/bin/cicada-sandbox", "run"]
```

The runner checks the run's commit out with the image's own git, and [the changes step](#the-changes-step) clones the
mirror with it too: a mirror made with `--ref-format=reftable` needs git 2.45 or later in the image. Debian trixie has
2.47; bookworm's 2.39 cannot read such a mirror, and the run ends `failed` with the reason `badInput`. The `command`
and `claude-code` targets are on trixie.

Name the image's tag in the catalog, with `pull = "never"` for an image that exists only on the Docker host
([local images](containers.md#local-images)):

```toml
[images.node-agent]
reference = "agent-command"
pull = "never"
```

- No image is published: build it from the tag's URL or from a checkout of the tag.
- The binary is static (musl), so it runs in any Linux image of its machine type. Build it on the machine type of your
  Docker hosts; amd64 and arm64 build natively.
- The Claude Code version is pinned on purpose: the harness is tested on that version's output.
- The image's user must be able to write `/out` and make `/work`. With the ready-made `Catalog` these folders come from
  the image, as no mount may be, hold or lie in them. In an image whose `/out` the user cannot write, the runner leaves
  no `end.json`, and the run ends `failed` with the reason `noEndFile`. A `/work` the runner cannot make, or a checkout
  that fails, ends the run `failed` with the reason `badInput`.

## Inside the container

`cicada-sandbox run` is the container's contract with the run. It reads `/in/run.json`, prepares `/work`, runs the
agent program, writes its events, and writes `/out/end.json` last, with an exit code per outcome. Nothing the agent
started runs after it: as process 1 of the container, the runner kills every other process before it checks the
result.

### The folders

- `/in`, which the runner only reads: `run.json` (`{"format": 1, "harness": …, "prompt": …}`, with an optional
  `"checkout": {"from", "commit"}`, `"outputSchema"` and `"changes": {"maxBytes": N}`, only with a
  checkout, `"keepThoughts": false` for a run that [keeps no thoughts](#keep-no-thoughts), and
  `"door": {"url", "token"}`, the run's door on its network, `http://door:8080`, and the
  run token, which the node writes for a run that has a door), `instructions/*.md` (joined in name order),
  `skills/<name>/` and the inputs, stored ones included. Another `format` or an unknown field is refused, and so is
  `changes` without a checkout or a door URL that is not `http://<host>:<port>`: the runner ends `badInput`.
- `/work`: the checkout of `commit` from the read-only mount `from`, detached; empty without a checkout. The program
  runs here. The runner checks the commit out with git in a cleared environment: no system or user git
  config of the image applies, so no filter, Git LFS smudge or `core.autocrlf` changes a file in `/work`. A file stored
  through LFS stays its pointer, as the node's mirror holds no LFS objects. The commit is resolved to its full id
  before the program starts.
- `/out`: `transcript.jsonl` (every event but `delta`, whole), `session/<session>.jsonl` (Claude Code's own session
  file, to continue the run later), `result.json` (written by the agent), `artifacts/` (the agent's
  [artifacts](#the-built-in-tools)), `changes/changes.patch` ([the changes step](#the-changes-step)) and `end.json`.
  The runner writes `end.json` last, over anything the agent wrote: `outcome`, `exitCode` (the program's), `reason`,
  `session`, `model`, `usage`, `lastSeq`, `message` and, for a run that asks, `changes`
  (`{"base", "patch": "written" | "none" | "tooLarge", "error"?}`).

**The session copy holds what Claude Code sent.** With the pinned Claude Code, `/out/session/<session>.jsonl` holds each
request as it went to the door (`api-request-blob` records: its messages, the `system` ones included; `api-request`
records: its parameters) and a `cost-state` record, whose `modelUsage` counts every request, side requests and searches
included. So a run's outputs hold everything the agent sent the LLM: guard them as you guard its transcript. With
`keepThoughts = false` the copy has no thinking blocks. The `cost-state` totals check the door's count without a sum of
tokens: in the recorded real runs they equalled it.

Each event is also one JSON line on stdout, at most 15 KiB (`runner::LINE_CAP`), as Docker splits a longer log line. A
longer event is cut, marked `"cut": true` and kept whole, with the same `seq`, in the transcript. These lines are the
container's log, so [following its log](containers.md#stream-a-log) shows the run live. Read events as `AgentEvent`
of `cicada-sandbox`: a kind it does not know stays `EventBody::Unknown`. Do not build on Claude Code's own
`stream-json` lines; the runner maps what it knows.

### Outcomes and exit codes

| Exit code | Outcome | When |
| --- | --- | --- |
| 0 | `completed` | The program exited 0 and, with a schema, wrote a result that matches it |
| 2 | `badInput` | Before the program starts: the run's file, its folders, its schema or its checkout are not usable, or the door's URL is not `http://<host>:<port>` |
| 3 | `programFailed` | The program could not start, exited with another code, was ended by a signal, or ended with a Claude Code reason other than `success`, such as `error_max_turns` |
| 4 | `invalidOutput` | With a schema: `result.json` is missing, not JSON or does not match it (draft 2020-12, nothing loaded from outside) |
| 5 | `stopped` | The runner got SIGTERM |
| 6 | `runnerFailed` | The runner's own I/O failed, it panicked, its command line was wrong, or the run's door did not answer `GET /ready` within 5 minutes; the cause is on stderr |

When several apply, the first in this order wins: stopped, bad input, program failed, invalid output.

### The changes step

When `run.json` asks for changes and the program ended by itself, the runner builds one binary patch of `/work`
against the checked-out commit ([ADR 0105](../adr/0105-changes-come-back-as-one-patch.md)):

- Untracked files are in it; files that `.gitignore` leaves out are not, but a tracked file that `.gitignore` matches
  stays.
- It is built in a fresh bare clone of the read-only mirror, with `/work` as its work tree and an index of its own. So
  it runs nothing the agent's repository configures (no hook, filter, diff driver or fsmonitor) and uses none of its
  index. Each git it runs has a private `HOME`, the runner's `PATH`, no system config and no hooks. The clone alone
  has a global config, which holds only the trust in the mirror.
- A folder below `/work` with its own `.git` that is not ignored is in the patch as a gitlink (git's rule), not as its
  files; one whose repository has no commit fails the step with an `error`.
- The step has 60 seconds, out of the run's time limit; past them its git is killed and the step records an `error`.
  Each git runs in a process group of its own, killed when it ends. As process 1 the runner kills every other process
  again after the step, before it copies the session and checks the result.
- The runner clears `/out/changes/` first, without following a link, so nothing the agent left there looks like its
  output, then writes `changes.patch`, which `git apply` applies to the commit. There is none when nothing changed,
  when the patch is over `maxBytes` (`tooLarge`) or when the step failed. A run that does not ask leaves `/out` as the
  agent wrote it.
- The step's failure ends the run as its program did, with the `error` in `end.json`'s `changes`.

The step hashes every file of `/work` again, so a file stored with CRLF in the commit under an explicit `text eol=lf`
attribute shows in the patch though the agent never touched it (git's own rule: `git status` shows it modified right
after a clone).

### Claude Code in the run

Claude Code runs with a config folder of the run's own (`CLAUDE_CONFIG_DIR`), so nothing in the image's home counts.
It reads no settings, skills or agents from the repository's `.claude/` (`--setting-sources user`). Its `CLAUDE.md` is
the run's instructions, then the checkout's own `CLAUDE.md` when there is one. Permission prompts are off
(`bypassPermissions`): the container is the boundary. Claude Code allows that only for a user that is not root. When the
run file's harness names an `effort`, the runner starts Claude Code with `--effort <level>` after
`--max-turns`; without it, no `--effort`. An older runner that does not know `effort` refuses a run file that names it
(`badInput`).

A Claude Code run reaches the LLM only through its [door](#the-runs-door). With a door in `run.json`,
after every `badInput` check and whatever the harness, the runner asks the door `GET /ready` every half second, each
try at most 2 seconds with the host looked up again, until a `204`. It then starts Claude Code with
`ANTHROPIC_BASE_URL` set to the door and `ANTHROPIC_API_KEY` to the run token, over any the image or the runner's
environment sets, and removes `ANTHROPIC_AUTH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN`, so a key in the image is never
used; an operator cannot give the agent a key of its own. It also sets the [proxy variables](#egress-through-the-door),
adds the door's `/mcp` to Claude Code's MCP config as the server `door`, and turns off WebFetch's preflight
(`skipWebFetchPreflight`). A `command` program with a door (a `command` run with an egress profile) waits
too and gets the proxy variables, but no LLM variable. The wait counts against the run's time limit:

- Past 5 minutes the runner ends `runnerFailed` with "the door did not answer GET /ready within 5 minutes". A door that
  stopped on its own makes the run `failed` (`door`) with the door's log tail; a door still starting, or running but
  unreachable, leaves the run `failed` (`runnerFailed`), with no door log tail
  ([operations](../operations.md#agent-runs-and-their-doors)).
- A SIGTERM while the runner waits ends the run `stopped`; the program never starts.

### The built-in tools

Claude Code in the run has three tools from the MCP server `cicada` (`cicada-sandbox mcp`, which the runner registers
beside the door's server `door`; no other MCP server of the image counts). In its stream they are `mcp__cicada__<tool>`.
They touch only the run's own files, and nothing reaches out. A command run does not get them.

- `submit_result {result}`: the agent's answer. Its tool schema holds the run's `outputSchema` under `result`, so a
  `$ref` such as `#/$defs/Step` of a schema made by schemars or Pydantic keeps its target. The answer is checked
  against the schema at once. One that does not match is a tool error naming its first 20 problems, and nothing is
  written, so the agent fixes it in the same run and calls again. A valid one is written to `/out/result.json`; the
  last valid call wins. With an output schema, the run's `CLAUDE.md` ends with a line that tells the agent to answer
  through `submit_result`.
- `report_progress {message}`: 1 to 2,000 characters; answers `ok`. The runner emits it as a `progress` event right
  after the call's result, when that result is not an error.
- `add_artifact {path, name?}`: copies a regular file at or below `/work` to `/out/artifacts/<name>`, with symlinks
  resolved, so a link cannot point out of `/work`; `name` defaults to the file's name. A name is 1 to 100 characters
  of `A-Z a-z 0-9 . _ -`, a file at most 10 MiB, and `/out/artifacts` holds at most 100 files. A name used again
  replaces its file.

Each of the 20 problems a refused `submit_result` names is cut at 1 KiB, as it quotes the wrong value. The
tool's input schema drops the output schema's root `$id` (and `$schema`), and a nested `$id` or a `$dynamicRef` is not
rewritten, so a schema that resolves references through a nested `$id` or a `$dynamicRef` may not resolve in the tool
schema. The runner's own check at the end uses the schema as it is.

The runner still checks the result at the end, as the agent can also write `/out/result.json` itself. The artifact
rules keep a well-meaning agent tidy; they are no security boundary. The run's output limit is.

### Stopping a run

[A stop over HTTP](#stop-a-run) and a cancel both come to this. The container actor stops a container with SIGTERM and,
10 seconds later, SIGKILL ([ADR 0066](../adr/0066-container-outputs-at-the-end.md)). The runner, as process 1, then
sends every other process SIGTERM and 3 seconds later SIGKILL, keeps the session and writes `stopped`.

- A stop before or during [the changes step](#the-changes-step) gives back no changes: its git is killed,
  `/out/changes/` is removed and `end.json` has no `changes`.
- The runner must be process 1 of the container: the image's entry point, without `--init`. Otherwise only the
  program's process group is killed, and a process that starts a session of its own (`setsid`) survives.
- A harness kills its program's whole process group as soon as the program exits, also when the run fails or is
  dropped (on Unix; on Windows only the program). As process 1, the runner kills every other process only once the
  program's stdout and stderr are closed: a process that left the group and holds them keeps the run open until it
  closes them or the run's time limit stops it.
- The checkout's `CLAUDE.md` is imported by its path, so the work folder's path must have no spaces (`/work` has
  none).

## Test a run

Run a host's agent runs on `FakeRuntime` and `MemoryOutputStore` with [`TestActors`](core.md#testing-with-testactors)
on virtual time. The fake plays the container: put the runner's files in its `/out`, end it, and read the run's
`RunEnd`:

<!-- doctest
# use cicada::agents::{CatalogConfig, Runs};
# struct FactoryRuns;
# impl Runs for FactoryRuns {
#     const TYPE: &'static str = "factory.agent-run";
#     const CONTAINER_TYPE: &'static str = "factory.agent-container";
# }
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let config: CatalogConfig = serde_json::from_value(serde_json::json!({
#     "images": {"node-agent": {"reference": "registry.example.com/agents/node:1"}},
#     "limits": {
#         "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
#         "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}
#     }
# }))?;
@@43
# Ok(())
# }
-->
```rust
use std::sync::Arc;
use std::time::Duration;

use cicada::actors::{FlowRun, FlowState, FlowStatus};
use cicada::agents::{AgentRun, AgentRuns, Author, Catalog, RunEnd, RunOutcome, RunRequest, RunSpec};
use cicada::containers::{Call, ContainerSettings, ContainerStatus, CopyFile, FakeRuntime, MemoryOutputStore};
use cicada::test::TestActors;
use serde_json::json;

let fake = FakeRuntime::new();
let runs = AgentRuns::<FactoryRuns>::new(
    Arc::new(Catalog::new(config)?),
    Arc::new(fake.clone()),
    ContainerSettings::new("agent-")?,
    Arc::new(MemoryOutputStore::new()),
);
let (flow, containers) = (runs.flow(), runs.containers());
let test = TestActors::builder().with(move |node| node.host(flow).host(containers)).build().await?;

let spec: RunSpec = serde_json::from_value(json!({
    "harness": {"kind": "command", "argv": ["sh", "-c", "make test"]}, "image": "node-agent",
    "prompt": "Run the tests", "outputSchema": {"type": "object", "required": ["summary"]}
}))?;
let run = FlowRun::<AgentRun<FactoryRuns>>::named("r1");
run.start(test.system(), RunRequest::new(spec, Author::new("ann", ["writers"]))).await?;
test.run_until_idle().await;

// The container the run created: its name is the output store's key of its /out.
let created = fake.calls().into_iter().find_map(|call| match call {
    Call::Create(spec) => Some(spec.name),
    _ => None,
});
let name = created.expect("the run created its container");
fake.put_file(&name, CopyFile::new("/out/end.json", r#"{"outcome": "completed", "exitCode": 0}"#));
fake.put_file(&name, CopyFile::new("/out/result.json", r#"{"summary": "all green"}"#));
fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
test.advance_time_by(Duration::from_secs(30)).await;

let state: FlowState<RunRequest, RunEnd> = test.state(&run).await;
assert_eq!(state.status, FlowStatus::Done);
let end = state.output.expect("a done run keeps its RunEnd");
assert_eq!((end.outcome, end.result), (RunOutcome::Completed, Some(json!({"summary": "all green"}))));
assert_eq!(end.outputs, Some(name));
```

[`tests/run.rs`](../../crates/cicada-agents/tests/run.rs) has a test for each outcome, the pools and the cancel, and
the [contract snapshots](core.md#contract-snapshots) of a test host's three types. The E2E class `AgentRunDockerTest`
runs command runs, `claude --version`, and Claude Code runs of a fake `claude` through a real door (its token, its
proxy, its MCP endpoint and the app's tools) on real Docker in the images above ([E2E tests](../../e2e/README.md)).
It also runs a `command` run whose `curl` reaches a listed host through its door without the LLM, and is
refused an unlisted one.
