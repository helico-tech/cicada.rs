# 0097. An agent sandbox

Date: 2026-12-12

## Status

Accepted by the owner on 2026-12-12 as the plan of the line below; each change's design settles its details.
Builds on [ADR 0056](0056-shared-external-resource-crates.md),
[ADR 0057](0057-a-reconciled-container-actor.md), [ADR 0066](0066-container-outputs-at-the-end.md),
[ADR 0085](0085-a-flow-as-the-caller-of-a-container-actor.md) and [ADR 0091](0091-a-flow-as-the-caller-of-the-pools.md).
The research behind it is in [its appendix](0097-an-agent-sandbox-research.md). No guarantee changes.

## Context

**Intent.** The highest-level ready-made piece of Cicada: a run that puts an AI agent in a container on one task and
answers once, which any app plugs in. Each part can be switched: the container runtime, the agent program, where the
transcript goes, what the agent may reach, its tools, its instructions and skills, and its data in and out.

**Who it is for** (owner, 2026-12-12):

1. Factory. Its generic agent run (Factory's ADRs 0022, 0023, 0029, 0034 and 0036) is the first user, and moving it
   onto this layer is the first real test.
2. An app with a UI in which people define automations, like OpenHands. It offers the agent its own tools over MCP,
   next to other MCP servers. The people who write automations are not trusted.

**What exists.** The container actor runs one container per actor and reports its end once (0057), with inputs,
secret files, progress through a file (0065), outputs at the end (0066), paged log reads (`logs_since`), the
`LogArchiver`, and networks that are `internal` and `isolated`. Flows call it and the permit and placement pools
(0085, 0091). Factory's run is a flow on these: a TOML task file becomes a fixed `RunSpec`; the container gets
`/in/task.json`, `/in/<files>` and `/repo`, and writes `/out/result.json` (checked against a schema) and
`/out/transcript.jsonl`.

**What Factory still lacks:** its agents reach any host (its issue 0098), the agent's shell can read the LLM
credential (its issue 0099), and its live view copies the whole transcript out of Docker every 5 seconds (its ADR
0027).

**Prior art.** Factory built a broad version once, under its tag `before-small-start`: network profiles each with an
egress proxy, an LLM gateway with a key per session and MCP tools behind it, an MCP server in the image
(`submit_result`, `add_artifact`, `report_progress`), toolkits, and a port with a fake and a contract test. It grew to
about 110,000 lines before one workflow ran for real, and was dropped (Factory's ADR 0022). The research finds the same
shape in E2B, Vercel, Docker Sandboxes, Cloudflare, Codex cloud and Claude Managed Agents: the agent in a box, and
outside it an egress proxy and a holder of credentials that the box never sees; a stream of typed events in which
only completed items are stored.

**Goals.** One run, one answer. Secrets never in the agent's container. Egress only to what the run may reach. A
transcript people can follow within a second. Plug-and-play: an app needs Docker and a little config.

**Non-goals for the first version.** Sessions (follow-ups, approvals, resume); pause, snapshot, fork and warm pools;
agent programs other than Claude Code; MCP servers that run as local programs; per-step network rules inside one run.
Keeping authors apart from each other (owner, 2026-12-12): runs have no owner, anyone the host lets in may watch any
run and use its outputs, and each MCP server has one credential for the whole app.

**Anti-goals.** Building everything generic before one real run works on it, as old Factory did. A trait for a seam
that has one implementation and no second user in sight.

## Decision

### Scope (owner, 2026-12-12)

- **One task, one answer.** A run takes a fixed spec, runs one agent program in one container to its end, and answers
  once. The answer keeps the agent program's session id, so a later "run that continues run X" needs no change to what
  a run is.
- **Untrusted authors.** Designed for people who are not admins; a host may run it as trusted at first. Untrusted
  means the run is kept from the host and the world, not from other authors.
- **Claude Code and plain commands** are the first two agent programs. The event model is shaped so that an adapter
  for ACP (Zed's Agent Client Protocol, which runs Codex, Gemini CLI, OpenCode and others) can come second.
- **A door per run.** Each run has its own network, with two containers: the agent and a door, which is the agent's
  only route out and the only one that holds secrets.

| Approach | Gives | Costs | |
| --- | --- | --- | --- |
| A door per run | Runs cannot reach each other; the door's config is the checked spec, so no shared state and no admin API; Docker only | One more container per run; the code that handles secrets is ours | **Chosen** |
| One shared door per node | Fewer containers | Live lookups of tokens and budgets make it a stateful service; runs share a network; old Factory spent 1,100 lines keeping its proxies in step | Not taken |
| Existing gateways (smokescreen, LiteLLM or Bifrost, Docker's MCP Gateway) | The least security code of our own | Three more services for every app; the app's own tools need our own MCP server anyway | Not taken |

### The parts

```
node of the host app                            Docker: the run's network (internal, isolated, this run only)
┌──────────────────────────────┐               ┌─────────────────────┐      ┌──────────────────────┐
│ the run (a flow)             │──creates────▶ │ agent container     │─────▶│ door container       │──▶ LLM API (real key)
│ the follower: stdout → hub   │◀──stdout───── │ cicada-sandbox run  │ only │ cicada-sandbox door  │──▶ remote MCP servers
│   → store → SSE to viewers   │               │ Claude Code/command │ route│                      │──▶ allowed hosts
│ routes: tools, inputs        │◀──────────────┼─────────────────────┼──────┤ app tools, inputs    │
└──────────────────────────────┘               └─────────────────────┘      └──────────────────────┘
```

1. **The run spec** (`RunSpec`): plain JSON that holds everything a run needs. A host builds it from a file or a
   database row, and the run stores it as its input; nothing is read later. It holds the harness
   (`claude-code { model, max_turns }` or `command { argv }`), the image (a catalog name), the prompt, the instructions
   (files such as `AGENTS.md`, and skill folders), the inputs (by value, at most 256 KiB together, or by reference),
   the mounts (catalog names of read-only folders or volumes that the host prepares, such as Factory's Git mirror),
   an optional Git checkout (a mount and a commit, checked out into a writable `/work`), the tools (catalog names),
   the egress profile (a catalog name), the limits (time, cost, CPU, memory, output size) and the output schema. It
   never holds a secret, and never an image reference, a host, a path or a URL that an author typed. A Git
   credential never enters a run: the host fetches, the run reads.
2. **The policy** (`RunPolicy`) checks a spec for an author and resolves its catalog names. A host calls it when an
   automation is saved, so the author sees a refusal at once; the run calls it again in its first step, against the
   policy of that moment, and the journal keeps the answer for a replay. A refusal names its rule. The ready-made
   `Catalog` is a policy from plain config: images, mounts, egress profiles (lists of hosts), MCP servers with their
   tools and secret names, models, limits per group of authors, and the trifecta rule. For that rule the catalog marks
   each mount, input kind, egress profile and tool with what it brings: `private` (data the host keeps from the
   world, such as its code), `untrusted` (content from outside the host's control, such as a web page or a ticket
   anyone can edit) and `exit` (a way to send data to someone outside, such as a web fetch or a tool that posts). A
   run that has all three is refused, for every author. The LLM upstream counts as none of them: the host trusts it,
   and the door closes its ways out (7).
3. **The run** is a flow under the host's type name, like Cicada's other flows. Its steps: check the spec; take a
   permit and a place when the host gives pools (as Factory's run does, 0091); make the run's network, `internal` and
   `isolated`, named and labelled after the run; start the door, then the agent, each a container actor child pinned to
   the place's node; wait for the agent's end; stop and remove both; remove the network; answer. Cancelling runs the
   same cleanup. It does not retry: the answer says why it failed, and a caller retries (the job graph can, 0061).
4. **The answer** (`RunEnd`) is one of `completed { result, summary }`, `refused`, `notStarted`, `timedOut`,
   `budgetExceeded`, `invalidOutput`, `failed { code, log tail }` and `stopped`. Each has the usage (tokens and cost),
   the agent program's session id, the output store's key for `/out`, and the transcript's last `seq`. The runner
   keeps the agent program's own session file in `/out`, so a later run can continue this one; it holds what the
   transcript holds.
5. **One binary, `cicada-sandbox`**, a static Linux build in a crate of its own: `run` in the agent container, `door`
   in the door container, and `mcp` as Claude Code's local MCP server for the built-in tools. One binary keeps the
   three in step. No Cicada runtime runs inside a container.
6. **The runner** (`cicada-sandbox run`) reads `/in/run.json`, fetches the inputs by reference through the door into
   `/in`, checks out the Git commit from its mount into `/work` when the spec names one (as Factory does from its
   mirror), and writes the instructions and skills where the agent program reads them. For Claude Code it writes the
   settings: `--setting-sources user`, so a repository's settings cannot turn the run's rules off; no permission
   prompts, as the sandbox is the boundary; the MCP servers `door` (over HTTP, with the run token) and `cicada` (local:
   `submit_result` checks its input against the schema and writes `/out/result.json`, `report_progress`,
   `add_artifact`); `ANTHROPIC_BASE_URL` at the door with the run token as the key; non-essential traffic off. It runs
   the agent program, writes each event as one JSON line on stdout and every event whole to `/out/transcript.jsonl`,
   checks `/out/result.json` against the schema, and exits.
7. **The door** (`cicada-sandbox door`) joins the run's network and one with a route out. It gets its config (the
   resolved hosts, tools, LLM upstream, budget and node URL) and the real credentials as secret files when it starts;
   the agent container gets none. Behind the run token it serves:
   - **the LLM** (Anthropic first): it swaps in the real key, keeps the response streaming, counts the usage in each
     response, and refuses the next request once the run's cost budget is spent, so the run ends `budgetExceeded`.
     The LLM API can itself reach the world (server-side web search and fetch, code execution, its MCP connector,
     files), so the door lets through only the endpoints it lists (messages and token counting) and the catalog's
     models, and refuses a request with a server-side tool or an MCP server in it unless the catalog names it;
   - **MCP** over HTTP: it lists only the run's tools, calls remote MCP servers with their credentials, and calls the
     node for the host app's tools;
   - **egress** as an HTTP `CONNECT` proxy for the profile's hosts, by name and without breaking TLS; it refuses
     private addresses unless the catalog names them;
   - **inputs by reference**, read from the node.

   The run token is random per run, and works only at that run's door, on that run's network, while the run lives. A
   leaked token gives no more than the agent already has.
8. **Transcripts.**
   - An event (`AgentEvent`) has a `seq` per run, from 1 without gaps; a time; the ids of its item and of its parent
     (inside a subagent); a kind (`started`, `message`, `thought`, `toolCall`, `toolResult`, `progress`, `usage`,
     `delta`, `ended`); and the agent program's own line. A `delta` (token by token) is for live viewers and never
     stored. A stdout line has a size cap, as Docker splits lines over 16 KiB: a payload cut there is marked as cut,
     and stays whole in `/out/transcript.jsonl` under the same `seq`.
   - A follower on the run's node follows the agent container's stdout as a stream. That is a new `ContainerRuntime`
     call: `logs_since` reads pages and is meant to be polled every few seconds. The follower sends events to a live
     hub in memory, and appends the stored kinds to the `TranscriptStore` about every half second. A restarted follower
     goes on from the store's last `seq`, and an append skips a `seq` already stored.
   - An SSE route serves a run's events from a `seq`: first from the store, then from the hub. A viewer on the run's
     node sees an event well under a second after the agent writes it; a viewer on another node reads the store about
     once a second. A push between nodes comes later.
   - A transcript is never in actor state.
9. **Tools.** The built-in tools run inside, as they touch only the run's own files. The host app's tools
   (`ToolProvider`) and remote MCP servers run outside, behind the door: a tool that needs a credential or the outside
   world is never inside. The ready-made `ActorTool` turns a call into a request to an actor and answers with its
   reply, within a time limit.
10. **Data out.** The container actor keeps `/out` in the `OutputStore` at the end (0066). The agent changes nothing
    outside itself: it gets no credential that can write, so a change comes back as files, a patch or a Git bundle,
    and the host decides what to do with it. When the spec asks, the runner writes the changes in `/work` to `/out`
    as a Git bundle of the new commits and a patch of what was not committed.
11. **Images.** The catalog names images. An agent image needs the agent program and `cicada-sandbox`, which one
    documented Dockerfile stage builds from the same tag. The door's image is a small one built the same way. Copying
    the binary in at start, so any image works unchanged, comes later: the node would need Linux builds of it for each
    machine type.

### The traits

What runs on the node is a trait; what the door enforces is config in the catalog (owner, 2026-12-12). The door is our
own binary in a container, and a host's Rust code cannot reach into it. Signatures below are sketches; each change's
design settles its own.

```rust
// Inside the container (the runner library). A host with its own agent program builds its own runner.
#[async_trait]
pub trait Harness: Send + Sync {
    fn name(&self) -> &'static str; // "claude-code", "command"; later "acp"
    async fn run(&self, ctx: &RunContext, events: &mut dyn EventSink) -> Result<HarnessEnd, HarnessError>;
}

// On the node.
#[async_trait]
pub trait RunPolicy: Send + Sync {
    async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, Refusal>;
}
#[async_trait]
pub trait ToolProvider: Send + Sync {
    fn tools(&self) -> Vec<ToolDef>;
    /// A call may arrive twice: keep it safe to repeat.
    async fn call(&self, run: &RunRef, tool: &str, input: Value) -> Result<Value, ToolError>;
}
#[async_trait]
pub trait TranscriptStore: Send + Sync {
    async fn append(&self, run: &RunRef, events: &[AgentEvent]) -> Result<(), StoreError>;
    async fn read(&self, run: &RunRef, after: u64, limit: usize) -> Result<Vec<AgentEvent>, StoreError>;
}
#[async_trait]
pub trait SecretStore: Send + Sync {
    async fn get(&self, name: &str) -> Result<Secret, SecretError>;
}
#[async_trait]
pub trait InputStore: Send + Sync {
    async fn open(&self, reference: &str) -> Result<InputReader, InputError>;
}
```

`RunContext` holds the spec, the paths, the door's URL and the run token; the harness owns its process, so an ACP
adapter can talk both ways later. `ContainerRuntime` gains the streaming log follow and an optional OCI runtime in the
spec, such as gVisor's `runsc`. `OutputStore` stays as it is. Ready-made: `Catalog`, `ActorTool`, a `TranscriptStore`
and an `InputStore` on an `OutputStore` (so one run's outputs can feed the next), memory versions of each for tests,
and the harnesses `ClaudeCode` and `Command`.

### Crates

- `cicada-agents`: the spec, the policy and the catalog, the run and its container jobs, the follower, the stores and
  the routes. It depends on `cicada-containers`; no other crate depends on it (0056).
- `cicada-sandbox`: the binary, and the runner library with `Harness`. It has no Cicada runtime.

### The line of changes

Each change is small, goes through the change loop, and has its design written with the owner. Proposed order:

1. `container-follow`: the streaming log follow in `ContainerRuntime`, Docker and the fake.
2. `sandbox-events`: `AgentEvent`, `Harness`, and the `ClaudeCode` and `Command` harnesses, tested on recorded
   streams. Shares no crate with 1, so the two can be built side by side.
3. `sandbox-runner`: `cicada-sandbox run` and `mcp`: `/in`, instructions, settings, built-in tools, `/out` and the
   result check.
4. `agent-run`: the spec, `Catalog`, and the run with the agent container on no network, so command runs work first.
5. `sandbox-door-llm`: the run's network and the door with the LLM pass-through and the budget.
6. `sandbox-door-egress`: the `CONNECT` proxy with the allow-list.
7. `sandbox-door-mcp`: MCP at the door, `ToolProvider`, `ActorTool` and remote MCP servers.
8. `agent-transcripts`: the follower, the hub, `TranscriptStore` and the SSE route.
9. `agent-inputs`: inputs by reference and `InputStore`.
10. `container-runsc`: the OCI runtime in the container spec.

Then Factory moves its run onto it, in Factory's repository.

### Left to each change's design

Names, fields, sizes and caps; the follower's batching; how the door reaches the node and with which token (scoped
tokens, 0087); how the run knows the door is ready; how usage is counted per LLM upstream; where Claude Code reads
skills; the catalog's format; how the run is pinned without pools.

## Consequences

- Factory can drop its own run machinery and closes its issues 0098 and 0099 with it. Its run becomes a new flow type,
  so its stores are wiped as its rules say for a contract change.
- Every run has two containers and a network, and needs Docker 28 or later for isolated networks.
- The door and the container are the security boundary. The door needs tests of its own: a refused host, a private
  address, a token from another run, a spent budget, a tool outside the run's list.
- A Docker container shares the machine's kernel. With untrusted authors, a host should use `runsc`.
- Claude Code's flags and stream change between versions. An image pins its version, and the Claude Code harness is
  tested on recorded streams.
- Every `ContainerRuntime` must implement the streaming follow, the fake included.
- Not in the first version: sessions, ACP and Codex, MCP servers as local programs, a push between nodes,
  subscription tokens at the door (an API key or a gateway key only), per-step network rules inside one run (a setup
  with network is a command run before the agent's run), and credentials injected for hosts other than the LLM and the
  MCP servers.
