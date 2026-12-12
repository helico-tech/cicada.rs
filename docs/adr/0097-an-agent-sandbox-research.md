# Agent sandboxes: how existing tools and protocols do it, and which seams recur

Research date: 2026-12-12. Sources are mostly vendor docs from 2025–2026; dates are given where a page shows one.
"(unsure)" marks claims I could not confirm from a primary source.

## Summary

Almost every agent sandbox product in 2026 uses the same split. A **harness** (the agent loop and model calls) talks
to a **compute** box (files, shell, processes). Around that box sit an **egress proxy outside it** and a
**credential broker**. The broker swaps placeholder tokens for real secrets at the network edge, so a secret never
enters the box. Vercel, Docker Sandboxes, Cloudflare, microsandbox, Claude Managed Agents and Anthropic's own
deployment guide all describe this. The transcript is an **append-only stream of typed events**: messages, tool calls,
tool results, usage and status. The durable unit is the *completed item*; token deltas are an optional, unpersisted
preview. You see this in Managed Agents (deltas "never persisted"), Codex (`item/completed` versus
`item/agentMessage/delta`) and Claude Code (`stream_event` is opt-in). Follow-up input, interrupt and permission prompts
are first-class protocol messages in ACP, the Codex app-server, the Claude Agent SDK and Managed Agents. A2A and AG-UI
model a permission prompt as a task that pauses for input. Lifecycle features differ most: pause with memory,
snapshot, fork/branch and warm pools. A generic layer should make these optional capabilities, not part of the
required trait. The seams that recur everywhere are: SandboxRuntime/Provider, Workspace/Manifest, AgentHarness
(adapter plus event normaliser), EgressPolicy, SecretBroker/LLM gateway, ToolProvider/MCP gateway, ApprovalGate,
TranscriptSink and Limits/Budget. They map closely onto cicada's container actor and the code factory's LLM proxy,
step scripts and transcript actor.

---

## 1. Sandbox products at a glance

| Product | Isolation | Lifecycle highlights | Egress control | Secrets at proxy? | Live output | Self-host |
|---|---|---|---|---|---|---|
| **E2B** | Firecracker microVM | Timeout 5 min default, up to 24 h (Pro); `kill`, pause/resume with memory or filesystem only, auto-pause/auto-resume; snapshots are one-to-many ([persistence](https://e2b.dev/docs/sandbox/persistence), [lifetime](https://docs.e2b.dev/faq/sandbox-lifetime)) | `allow_out`/`deny_out` (IP, CIDR, domains); `updateNetwork` replaces the rules; bring-your-own proxy ([internet access](https://docs.e2b.dev/network/internet-access)) | Not documented (unsure) | Command stdout/stderr callbacks | Yes: `e2b-dev/infra`, Apache-2.0, Terraform on GCP/AWS ([open source](https://e2b.dev/open-source)) |
| **Daytona** | Containers by default, VM sandboxes as well; sources conflict ([LogRocket](https://blog.logrocket.com/comparing-ai-agent-sandbox-platforms-e2b-modal-daytona-and-more/)) (unsure) | States running → stopped → archived; auto-stop 15 min, auto-archive 7 days, auto-delete off by default; container snapshots hold the filesystem, VM snapshots add memory ([snapshots](https://www.daytona.io/docs/en/snapshots)) | Domain or CIDR allowlist, `network_block_all`; can change while running ([network limits](https://www.daytona.io/docs/en/network-limits)) | Not found | Process/exec APIs | Was AGPL; 2026 reports say it went closed source (unsure) |
| **Modal Sandboxes** | gVisor (VM option too) | `timeout` 5 min default, max 24 h; `idle_timeout`; filesystem snapshots are images that last until deleted; memory snapshots expire after 7 days ([snapshots](https://modal.com/docs/guide/sandbox-memory-snapshots)) | `block_network` (cannot be undone), `outbound_cidr_allowlist` (CIDR only) ([networking](https://modal.com/docs/guide/sandbox-networking)) | Not found | `exec` streams; tunnels for ports | No |
| **Vercel Sandbox** | Firecracker microVM | Persistent by default: snapshot on stop, resume boots a new session; 5 min default, up to 24 h; snapshots expire 30 days after last use ([duration guide](https://vercel.com/kb/guide/vercel-sandbox-duration-and-persistence), 2026-09) | Firewall on the host, outside the VM; SNI and CIDR rules; allow-all, deny-all or custom; DNS filtered ([blog, Aug 2026](https://vercel.com/blog/a-sandbox-without-a-network-boundary-is-only-half-a-sandbox)) | **Yes**: `transform` rules inject headers; editable at runtime; the box needs the proxy CA ([changelog](https://vercel.com/changelog/safely-inject-credentials-in-http-headers-with-vercel-sandbox)) | Command streams | No |
| **Cloudflare Sandbox SDK / Containers** | Container on Cloudflare Containers (VM-backed, unsure) | Backed by a Durable Object; sleeps (`sleepAfter`); backups to R2 restore as a copy-on-write overlay; sessions and FUSE mounts are lost on sleep ([backups](https://developers.cloudflare.com/sandbox/guides/backup-restore), 2026-02) | `allowedHosts`/`deniedHosts`, `enableInternet=false`; **outbound Workers** handle egress on ports 80/443 ([outbound](https://developers.cloudflare.com/sandbox/guides/outbound-traffic/)) | **Yes**: the outbound Worker holds the secrets ([changelog 2026-04-13](https://developers.cloudflare.com/changelog/post/2026-04-13-sandbox-outbound-workers-tls-auth/)) | `execStream` | No |
| **Fly Machines / Sprites** | Firecracker | Machines: suspend/resume with memory (≤2 GB) ([docs](https://fly.io/docs/reference/suspend-resume/)). Sprites: persistent computers that sleep when idle, with checkpoint/restore ([Sprites](https://fly.io/sprites.md), Jan 2026) | Sprites: DNS-based allowlist, set only from outside through the Policy API ([networking](https://docs.sprites.dev/concepts/networking/)) | "Connectors" with brokered credentials (details unsure) | CLI/API exec | No |
| **Runloop** | Devbox VM (type unsure) | Blueprints (image builds); disk snapshots that can be forked or rolled back; suspend keeps the disk but not memory | `NetworkPolicy` (`allow_all`, `allowed_hostnames`, devbox-to-devbox); separate build-time and runtime policies ([docs](https://docs.runloop.ai/docs/devboxes/blueprints/network-policies)) | Not found | Exec APIs | Unsure |
| **Morph Cloud** | VM ("Infinibranch") | snapshot → `branch(count=N)` clones; vendor claims <250 ms ([branch](https://cloud.morph.so/docs/documentation/instances/branch)) | Not found | Not found | Exec/SSH | No |
| **Northflank** | Kata + Cloud Hypervisor (CPU), gVisor (GPU), Firecracker ([product](https://northflank.com/product/sandboxes)) | Long-running or ephemeral services | Not researched | Not researched | Logs | BYOC (vendor claim) |
| **microsandbox** | libkrun microVM (KVM / Hypervisor.framework) | Local; per-call or long-lived | `allowed_hosts`/ports, DNS filtering, TLS interception ([README](https://github.com/superradcompany/microsandbox)) | **Yes**: placeholder secrets swapped only for allowed hosts | SDK streams | Yes (OSS) |
| **Docker Sandboxes (`sbx`)** | microVM per sandbox with a private Docker engine | VM kept between runs; `sbx rm` deletes it; workspace passthrough at the same path, or **clone mode** with a read-only source and a private clone ([architecture](https://docs.docker.com/ai/sandboxes/architecture/)) | Host-side forward proxy for all TCP; allow/deny policy; network log | **Yes**: placeholder in the VM, real value added on the host | Agent TUI | Local free; Docker cloud paid |
| **Dagger container-use** | Docker containers (Dagger) | One environment per agent, on git branch `container-use/<env>`; history in git notes ([InfoQ](https://www.infoq.com/news/2025/08/container-use)) | Not a focus | No | Via MCP | Yes (OSS) |
| **Anthropic `srt`** | OS sandbox (bubblewrap / Seatbelt), no VM | Per process | Proxy allowlist (`allowedDomains`, `deniedDomains`); no TLS inspection by default ([repo](https://github.com/anthropic-experimental/sandbox-runtime)) | No | n/a | Yes (OSS) |
| **Claude Managed Agents** | Anthropic container per session, or **self-hosted worker** | Sessions are stateful and resumable; history kept server-side ([overview](https://platform.claude.com/docs/en/managed-agents/overview)) | `limited` with `allowed_hosts`, `allow_package_managers`, `allow_mcp_servers`; or `unrestricted` ([environments](https://platform.claude.com/docs/en/managed-agents/environments)) | **Yes**: vault credentials, the box sees a placeholder ([platform page](https://claude.com/platform/claude-managed-agents)) | SSE plus a persisted event log | Sandbox: yes (worker polls a queue); whole service: yes |
| **OpenAI Codex cloud** | Container | Setup phase, then agent phase; the container is cached | Agent phase offline by default; domain allowlist and HTTP-method limits; everything goes through an HTTP proxy ([agent internet](https://developers.openai.com/codex/cloud/agent-internet)) | **Secrets removed before the agent phase** | Task logs | No |
| **OpenHands** | Docker container running `agent-server` | Workspaces: Local / Docker / RemoteAPI ([SDK arch](https://docs.openhands.dev/sdk/arch/overview)) | Not a focus | `SecretRegistry` (unsure) | WebSocket events | Yes (OSS) |
| **GitHub Copilot coding agent** | Ephemeral Actions runner | `copilot-setup-steps.yml` job | Firewall with a recommended plus a custom allowlist; **only for the agent's Bash tool, not MCP or setup steps** ([firewall](https://docs.github.com/en/copilot/how-tos/use-copilot-agents/coding-agent/customize-the-agent-firewall)) | `COPILOT_MCP_*` secrets go only to MCP servers | PR session log | No |
| **Cursor cloud agents** | VM | `.cursor/environment.json`, Dockerfile or snapshot "Builds" ([setup](https://cursor.com/docs/cloud-agent/setup)) | Three access modes plus an allowlist (unsure: the docs URL now redirects off-site) | Encrypted secrets | API v0 has launch, `followup` and conversation endpoints | No |
| **Coder** | Your own workspaces (Terraform templates) | Long-lived workspaces; Coder Tasks | **Agent Firewall** (renamed from Agent Boundaries in Apr 2026): process-level allowlist ([docs](https://coder.com/docs/ai-coder/agent-firewall.md)) | **AI Gateway** (renamed from AI Bridge) centralises LLM keys | AgentAPI | Yes |
| **k8s `agent-sandbox`** | Pod plus a runtimeClass (gVisor/Kata) | CRDs `Sandbox`, `SandboxTemplate`, `SandboxWarmPool`, `SandboxClaim` ([docs](https://agent-sandbox.sigs.k8s.io/docs/), [k8s blog 2026-03-20](https://kubernetes.io/blog/2026/03/20/running-agents-on-kubernetes-with-agent-sandbox)) | NetworkPolicy | No | Pod logs | Yes |
| **Devin** | VM per session | `snapshot_id`; `session_secrets` (Jan 2026); `structured_output_schema` ([API](https://docs.devin.ai/api-reference/release-notes)) | Not found | Session secrets | ACP for live interaction ([SDK](https://docs.devin.ai/sdk/api/package-overview.md)) | No |
| **Imbue Sculptor** | Local Docker container per agent | "Pairing mode" mirrors the agent's branch into your checkout in both directions ([docs](https://docs.imbue.com/features/pairing-mode)) | n/a | n/a | UI | Local |

**Isolation technologies.** Anthropic's deployment guide ranks them as follows
([secure deployment](https://code.claude.com/docs/en/agent-sdk/secure-deployment)):

- **OS sandbox (`srt`)**: very low overhead, but it shares the host kernel.
- **Plain containers**: the strength depends on the setup. The guide recommends `--cap-drop ALL`, `--read-only`,
  `--network none` and a Unix-socket proxy.
- **gVisor**: a userspace kernel. It costs about 2× on simple syscalls and up to 10–200× on heavy file I/O.
- **Firecracker**: boots in under 125 ms with under 5 MiB of overhead. The VM has *no network interface* and reaches a
  host proxy over `vsock`.
- **Kata**: an OCI runtime that wraps each pod in a VM. Northflank uses it with Cloud Hypervisor.
- **Apple Containerization**: one lightweight VM per container on macOS 26, written in Swift, released in June 2025
  ([repo](https://github.com/apple/containerization)). It gives the same model locally on a Mac.

---

## 2. Agent interface protocols

| Protocol | Transport | Transcript unit | Deltas | Usage / cost | Follow-up | Interrupt | Permission prompt | Replay |
|---|---|---|---|---|---|---|---|---|
| **Claude Code `stream-json` / Agent SDK** | NDJSON on stdio | `SDKMessage`: `system/init` (tools, `mcp_servers`, model, skills, plugins), `assistant` (full message, `parent_tool_use_id`), `user` (tool results), `result` | `stream_event`, only with `--include-partial-messages` | `result`: `total_cost_usd`, `usage`, `modelUsage`, `num_turns`, `permission_denials`; subtypes include `error_max_turns` and `error_max_budget_usd` | `--input-format stream-json` user messages | `interrupt()`, only in streaming-input mode | `canUseTool` callback → `allow` (may rewrite input) or `deny` | `resume`, `forkSession`, `resumeSessionAt` ([TS ref](https://code.claude.com/docs/en/agent-sdk/typescript)) |
| **Codex `exec --json`** | JSONL on stdout | `thread.started`, `turn.started`, `item.started`/`updated`/`completed`, `turn.completed`/`turn.failed`, `error` | `item.updated` | Tokens only: `input_tokens`, `cached_input_tokens`, `output_tokens`, `reasoning_output_tokens` | `codex exec resume <id>` | Kill the process | None; sandbox mode decides | Resume by ID ([non-interactive](https://learn.chatgpt.com/docs/non-interactive-mode)) |
| **Codex app-server** | JSON-RPC over stdio (WebSocket is experimental) | Thread → Turn → Item (`agentMessage`, `commandExecution`, `fileChange`, `mcpToolCall`, …) | `item/agentMessage/delta` | `thread/tokenUsage/updated` | `turn/start`, `turn/steer` | `turn/interrupt` | `item/commandExecution/requestApproval`, `item/fileChange/requestApproval` → `accept`/`acceptForSession`/`decline`/`cancel` | `thread/resume`, `thread/fork` ([app-server](https://learn.chatgpt.com/docs/app-server)) |
| **ACP (Zed)** | JSON-RPC 2.0; the agent runs as the client's subprocess | `session/update` with `agent_message_chunk`, `agent_thought_chunk`, `tool_call`, `tool_call_update`, `plan`, `usage_update`, … | Chunks are the native unit | `usage_update` | `session/prompt` | `session/cancel` → stop reason `cancelled` | `session/request_permission` (client side) | `session/load` replays history as `session/update` ([prompt turn](https://agentclientprotocol.com/protocol/prompt-turn)) |
| **Claude Managed Agents** | REST + SSE | `user.message`, `agent.message`, `agent.tool_use` (with `evaluated_permission`), `agent.tool_result`, `agent.mcp_tool_use`, `session.status_*` | `event_start`/`event_delta`, opt-in and never persisted | `session.usage` (`list_cost`), `span.model_request_end` | `user.message` (steering is allowed mid-run) | `user.interrupt` | `user.tool_confirmation`; idle with `requires_action` | Full persisted event list ([reference](https://platform.claude.com/docs/en/managed-agents/reference)) |
| **OpenHands** | REST + WebSocket | Append-only `Event`s: `MessageEvent`, `ActionEvent`, `ObservationEvent`, `UserRejectObservation`, `AgentErrorEvent`, `PauseEvent`, `ConversationStateUpdateEvent` | n/a | LLM metrics (unsure) | Send a message | `PauseEvent` | Confirmation mode | The conversation owns and persists the log ([events](https://docs.openhands.dev/sdk/arch/events)) |
| **AG-UI** | HTTP/SSE events, agent → UI | `RUN_*`, `STEP_*`, `TEXT_MESSAGE_START/CONTENT/END`, `TOOL_CALL_START/ARGS/END`, `STATE_SNAPSHOT/DELTA` (JSON Patch), `MESSAGES_SNAPSHOT` | Native | Not core | A new run | n/a | **Draft**: a run finishes with an interrupt outcome; the next run carries `resume[]` ([interrupts](https://docs.ag-ui.com/concepts/interrupts)) | Snapshots |
| **A2A** (v1.0 Mar 2026, Linux Foundation) | JSON-RPC/HTTP, SSE | `Task` with states (`working`, `input-required`, `auth-required`, `completed`, …); `TaskStatusUpdateEvent`, `TaskArtifactUpdateEvent` (append/lastChunk) | Artifact chunks | Not core | A message on the task | `cancel` | `input-required` / `auth-required` | Get the task ([life of a task](https://a2aproject.github.io/A2A/dev/topics/life-of-a-task)) |
| **Coder AgentAPI** | HTTP + SSE around a terminal emulator | Messages parsed from screen output | Screen diffs | None | `POST /message` | Keystrokes | Screen-scraped | `GET /messages` (endpoints from a third-party source, unsure) ([repo](https://github.com/coder/agentapi)) |
| **Rivet Sandbox Agent** | Rust daemon in the sandbox, HTTP/SSE | A "universal schema" across Claude Code, Codex, OpenCode and Amp; synthetic events fill gaps | Yes | Unsure | Yes | Yes | Yes | **Persistence is left to the caller** ([changelog, Jan 2026](https://rivet.dev/changelog/2026-01-28-sandbox-agent-sdk/)) |

What I take from this: ACP is now the de-facto *interactive* normaliser. Zed's registry lists Claude (through an
adapter by Anthropic, Zed and JetBrains), Codex, Gemini CLI, Copilot CLI, OpenCode and others
([registry](https://zed.dev/blog/acp-registry)), and Devin uses it for live interaction. For *headless batch* jobs,
the native JSON streams (Claude `stream-json`, Codex `--json`) are richer and give cost or usage directly.

---

## 3. Themes

### 3.1 Lifecycle

- **Common verbs**: create (from a template, image, blueprint or snapshot), exec, stop, destroy. Almost all products
  add a timeout that kills by default: E2B's `onTimeout: 'kill'`, Modal's 5-minute default, Vercel's 5 minutes.
- **The lifecycle ladder** (each rung is optional):
  - pause with **filesystem only** (Runloop suspend, Daytona container snapshot, Vercel persistent sandbox);
  - pause with **memory** (E2B, Fly suspend, Daytona VM, Modal memory snapshots that expire after 7 days);
  - **snapshot as a template**, one-to-many (E2B, Modal `snapshot_filesystem` → Image, Runloop);
  - **fork/branch** into N copies (Morph `branch(count)`, Runloop fork, Claude SDK `forkSession`, Codex
    `thread/fork`).

  Agent sessions fork at the *conversation* level as well as the *machine* level. The Claude SDK warns that a fork
  "doesn't include file checkpoints".
- **Long-running versus per-task.** Sprites, Coder and Docker `sbx` keep a computer that persists. E2B, Modal and
  Codex cloud are per task. Managed Agents separates a long-lived *session* (conversation plus sandbox state) from a
  per-session *container*. Kubernetes `agent-sandbox` adds **warm pools** with claim semantics to hide cold starts.
- **Self-hosted compute with a hosted harness.** Managed Agents environments of type `self_hosted` are a **work queue**.
  Your worker claims a session and runs each tool call locally ([self-hosted](https://platform.claude.com/docs/en/managed-agents/self-hosted-sandboxes)).
  OpenAI's Sandbox Agents (Apr 2026) name the same split: harness (control plane) versus compute (execution plane)
  ([guide](https://developers.openai.com/api/docs/guides/agents/sandboxes)).

### 3.2 Live transcripts

- **Two layers.** The durable layer holds completed items: messages, tool calls with input, tool results, status and
  usage. The preview layer holds deltas. Managed Agents makes this explicit: deltas are stream-only and "never
  persisted". Codex keeps `item/completed` apart from `item/agentMessage/delta`. In Claude, `stream_event` is opt-in.
  For a durable store, persist items and fan deltas out over a lossy channel.
- **Correlation IDs.** Every protocol links tool results to tool calls (`toolUseID`, `toolCallId`, item IDs) and nests
  sub-agents (`parent_tool_use_id`, ACP `subagent_update`, Managed Agents threads). A normalised schema needs
  `session_id`, `seq`, `item_id`, `parent_id` and a `kind`.
- **Replay.** ACP `session/load` re-streams history as ordinary updates. Managed Agents lists the full event history.
  Claude and Codex keep session files on disk inside the box, so if the box dies the host must keep its own copy.
  Rivet's daemon says plainly that persistence is the caller's job.
- **"Live-ish" UIs.** Status events (`session.status_running/idle`, `turn.started/completed`) and liveness pings
  (Claude `ping` stream events, `span.outcome_evaluation_ongoing`) let a host show progress without token deltas.
- **Normalisation across CLIs.** There are three approaches:
  - adapters to ACP;
  - a universal schema (Rivet; OpenHands' event types);
  - screen scraping (AgentAPI), which is fragile when the TUI changes.

  The adapter approach wins for structured CLIs.

### 3.3 Egress and network

- **Default-deny plus an allowlist** is the consensus: `srt`, Managed Agents `limited`, Codex agent phase, Sprites,
  Runloop, Copilot, Coder Agent Firewall.
- **Enforcement outside the box** is the key property. Vercel's firewall runs on the host "where code inside the
  sandbox cannot modify or disable it". Sprites' policy "cannot be changed by the Sprite itself". Docker routes all TCP
  through a host proxy. Firecracker can be given no network device at all, only `vsock` to a proxy.
- **What gets matched**: SNI or hostname (Vercel, Docker, `srt`), DNS (Sprites; E2B lets 8.8.8.8 through for domain
  rules), CIDR (Modal, E2B, Daytona), HTTP method (Codex cloud), and port (Cloudflare intercepts only 80/443; Managed
  Agents returns a 403 that names the blocked host).
- **CONNECT versus MITM.** A CONNECT proxy sees only the hostname. Domain fronting can bypass it, a limitation `srt`
  itself documents. Header injection or path rules need TLS termination and a CA trusted in the box (Vercel,
  Cloudflare's `interceptHttps`, microsandbox, Docker).
- **Policy changes per phase.** Codex cloud runs setup with network and secrets, then the agent without them. Runloop
  has separate build-time and runtime policies. Vercel suggests "inject during setup, then remove". Daytona, E2B and
  Cloudflare can change rules at runtime. This matches the code factory's step scripts (clone → setup → agent →
  verify).
- **Known gaps.** Copilot's firewall does **not** cover MCP servers or setup steps. Allowed hosts are allowed for *any*
  operation, including `git push` and package publishing (Managed Agents' "risks of allowed hosts").

### 3.4 Credentials and LLM access

- **The placeholder pattern**: the box holds `sk-placeholder`; the proxy matches the destination and swaps in the real
  value. Vercel, Docker (with the host OS keychain), microsandbox, Cloudflare outbound Workers, Managed Agents vaults,
  and Envoy's `credential_injector` in Anthropic's guide all do this. Brokering by *destination* stops a placeholder
  from being sent to an attacker's host.
- **The LLM gateway** is a special case of the same thing. Set `ANTHROPIC_BASE_URL` (plain HTTP, so the proxy can read
  and change requests) or an OpenAI-compatible base URL, with a per-job virtual key
  ([Claude Code LLM gateway](https://code.claude.com/docs/en/llm-gateway)). LiteLLM virtual keys add `max_budget`,
  `budget_duration`, per-model budgets and an upper bound on generated keys
  ([key budgets](https://docs.litellm.ai/docs/proxy/key_budgets)). Coder sells this as "AI Gateway".
- **Other options**: remove secrets before the agent runs (Codex cloud); scope secrets to MCP servers only (Copilot's
  `COPILOT_MCP_` prefix); proxy through a tool, where an MCP or custom tool performs the authenticated call outside
  the box (Anthropic's "git proxy" example). Managed Agents says never to give the agent a Claude API key, "even in a
  vault".
- **Budgets.**
  - Managed Agents: a hard `budget.max_list_cost` in US cents, checked *between* model requests, so it may overshoot by
    one request. The session goes idle with `stop_reason: budget_reached` rather than terminating, and raising the
    budget resumes it ([budgets](https://platform.claude.com/docs/en/managed-agents/budgets)).
  - Claude SDK: `maxBudgetUsd` (a client-side estimate) and `maxTurns`.

### 3.5 MCP

- **Outside the box, behind a gateway**, is the hardened pattern. In Docker Sandboxes the agent sees one gateway
  endpoint. stdio servers run on the host, header secrets are stored as `mcp:<server>:<placeholder>`, OAuth tokens stay
  in the host keychain, and Cedar policies decide which tools may run ([MCP gateway](https://docs.docker.com/ai/sandboxes/mcp-gateway/)).
  Docker's MCP Gateway adds pre- and post-call **interceptors**. A secondary review reports two critical advisories in
  July 2026 (unsure).
- **Remote MCP declared on the agent.** Managed Agents connects to streamable-HTTP servers using vault credentials. It
  uses **MCP tunnels** for private ones, or a self-hosted worker can serve MCP tools as custom tools. The sandbox's
  egress needs `allow_mcp_servers`.
- **Inside the box.** Devcontainers check a `.mcp.json` into the repo. Copilot only supports tools (no resources or
  prompts) and does not support OAuth remote servers. Its `tools` key gives a per-server tool allowlist.
- **Passed by the host at session start.** ACP's `session/new` takes `mcpServers` (stdio `command`/`args`/`env`, or
  `http` with `headers`). The *client* decides which tools the agent gets, which suits a host that owns policy.
- **Allowlists** live at several layers: per server (`tools: [...]`), per agent (Claude `allowedTools`, Managed Agents
  permission policies `always_allow`/`always_ask`/`auto`), and at the gateway (Cedar, interceptors).

### 3.6 Skills and instructions

- **Shared standards.** `AGENTS.md` (OpenAI, now under the Agentic AI Foundation) and **Agent Skills** (`SKILL.md`
  folders; Anthropic donated them to the AAIF on 2026-10-22,
  [announcement](https://www.anthropic.com/news/donating-agent-skills-to-the-agentic-ai-foundation)). Claude reads
  `CLAUDE.md`/`AGENTS.md`; Codex reads `AGENTS.md`.
- **Injection points.**
  - Repository files.
  - Agent definition: Managed Agents' *agent* holds model, system prompt, tools, MCP servers and skills; the worker
    downloads skills into the sandbox.
  - SDK options: Claude `skills`, `plugins`, `settingSources` (set `[]` to ignore repo and user settings).
  - Managed policy: `/etc/claude-code/managed-settings.json`, which has the highest precedence.
  - Mid-session: Managed Agents `system.message`.
  - OpenAI's Sandbox Agents: `base_instructions` plus a `skills` capability that copies skills into the workspace.
- **Isolation concern.** Repository instructions are untrusted input. Using `settingSources: []` together with managed
  settings lets a host lock down behaviour that a cloned repo could otherwise change.

### 3.7 Data in and out

- **In.**
  - Declarative manifests. OpenAI's `Manifest` has `File`, `Dir`, `GitRepo`, S3/GCS/R2/Azure mounts, `environment`
    and `users`. Managed Agents has `github_repository`, `file` and `memory_store` resources, but self-hosted
    environments accept only `memory_store`. E2B, Modal and Runloop use templates or blueprints.
  - Imperative file upload plus a clone inside the box.
  - A host bind mount (devcontainer; Docker passthrough).
- **Out.**
  - Final structured output: Claude `outputFormat` → `structured_output`; Codex `--output-schema` and `-o`; Devin
    `structured_output_schema`.
  - Diffs on a **git branch**: container-use's `container-use/<env>`; Docker clone mode with a `sandbox-<name>`
    remote; Sculptor; Copilot pull requests.
  - An artifacts directory (`output/`) read after the run.
  - A2A artifact events streamed during the run.
  - Snapshots as an output in their own right.
- **Trusted publish outside the box** is the common safe pattern. The box produces a branch or patch, and a trusted
  step with real credentials pushes or opens the PR. Anthropic's guide recommends routing git through a proxy or tool
  outside the boundary.

### 3.8 Task spec and multi-turn

- **A task is** a prompt plus structured context (repo, files) plus an optional output JSON Schema. Managed Agents adds
  `user.define_outcome` with an evaluator loop (`span.outcome_evaluation_*`).
- **Multi-turn**: send another user event or turn (`turn/start`, `session/prompt`, `user.message`, Cursor
  `followup`). **Steering** a running turn is explicit in Codex (`turn/steer`) and Managed Agents (send a
  `user.message` while running).
- **Human in the loop**: permission requests that block until answered.
  - Claude `canUseTool` never times out.
  - Codex decisions include "accept for session".
  - ACP permission options carry kinds.
  - Managed Agents goes idle with `requires_action`.
  - AG-UI and A2A end or pause the run (`input-required`) and resume with an answer.

  For a durable host, model a permission request as a **persisted pending state with an ID**, not an in-memory
  callback.

### 3.9 Limits and observability

- **Limits.**
  - Wall clock: per sandbox (5 min to 24 h), per exec, idle timeout.
  - Resources: CPU, memory, PIDs, disk.
  - Turns: `maxTurns`, ACP `max_turn_requests`.
  - Money: Managed Agents' budget also prices running time at $0.08/h.
  - Stop reasons are typed everywhere (`error_max_turns`, `error_max_budget_usd`, `budget_reached`, `max_tokens`,
    `refusal`, `cancelled`).
- **Observability.**
  - OpenTelemetry GenAI conventions define `invoke_agent` and `execute_tool {name}` spans, still marked "Development"
    ([spec](https://opentelemetry.io/docs/specs/semconv/gen-ai/gen-ai-agent-spans/)).
  - Claude Code exports OTel metrics and logs; traces are a beta behind `CLAUDE_CODE_ENHANCED_TELEMETRY_BETA`
    ([monitoring](https://code.claude.com/docs/en/monitoring-usage)).
  - Managed Agents emits `span.model_request_*` events with `model_usage`.
  - Proxy logs are the audit trail for egress: Docker's network log, Copilot's blocked-request warnings on the PR.

### 3.10 Recurring interface boundaries

| Seam | Seen as |
|---|---|
| Runtime / Provider | OpenAI `*SandboxClient` (Blaxel, Cloudflare, Databricks, Daytona, Docker, E2B, Modal, Unix-local, Vercel); OpenHands `Workspace`; Managed Agents environment `cloud` / `self_hosted`; k8s `SandboxTemplate` |
| Workspace / Manifest | OpenAI `Manifest`; Managed Agents resources; Cursor `environment.json`; Runloop blueprints |
| Harness / AgentAdapter | ACP agents; Rivet adapters; AgentAPI; Claude SDK `query()`; Codex app-server |
| EgressPolicy | Runloop `NetworkPolicy`; Vercel network policy; Sprites Policy API; Managed Agents `networking` |
| SecretBroker / CredentialInjector | Vercel `transform`; Cloudflare outbound handler; Docker `sbx secret`; Managed Agents vaults; Envoy `credential_injector` |
| LLM gateway | `ANTHROPIC_BASE_URL` + LiteLLM; Coder AI Gateway |
| ToolProvider / MCP gateway | Docker MCP gateway; ACP `mcpServers`; Managed Agents MCP connector, tunnels and custom tools |
| Approval gate | `canUseTool`; ACP `request_permission`; Codex `requestApproval`; `user.tool_confirmation` |
| Transcript sink | Managed Agents event log; OpenHands event log; Rivet "persist anywhere" |

---

## 4. Recommended seams for a generic agent sandbox (cicada)

The layer should reuse cicada's existing container actor and `ContainerRuntime`. I suggest nine traits. Each lists the
minimum required contract plus optional capabilities. A provider reports its capabilities the way ACP `initialize`,
Claude's `capabilities` and Codex's `experimentalApi` do, so hosts can degrade gracefully.

1. **`SandboxRuntime` (Provider)**: the existing `ContainerRuntime`, widened.
   - **Required**: create from an image or template with resources and labels, exec with streamed stdout/stderr and an
     exit code, put/get files or tarballs, stop, destroy, a wall-clock timeout, and attach to a named isolated network.
   - **Optional**: pause (filesystem or memory), snapshot to a template, fork/branch(n), warm-pool claim, exposed ports.
   - **Implementations**: Docker today; later Apple Containerization, Firecracker or `agent-sandbox`, and hosted
     E2B/Modal/Vercel/Daytona. The harness must never assume memory pause.

2. **`Workspace` / `Manifest` (data in and out)**.
   - **Inputs**, declarative: git repo at a ref, files, mounts, env (each entry marked secret or plain), run-as user.
   - **Outputs**: a structured result (JSON validated against a schema), a git branch or patch, an artifacts directory,
     and an optional snapshot.
   - **Rule**: output is *proposed*, never published. Publishing is a separate trusted step outside the box. This
     matches the code factory and Anthropic's guidance.

3. **`AgentHarness` (adapter)**.
   - **Contract**: start a session with a task spec (prompt, output schema, limits) and get back a typed event stream;
     plus `send_input` (follow-up or steer), `interrupt`, `answer_permission(id, decision)`, `resume(session_ref)` and
     an optional `fork`.
   - **Adapters**: Claude `stream-json` or the Agent SDK, Codex `exec --json` or app-server, and ACP as the generic
     path for everything else.
   - **Capability flags**: `steer`, `interrupt`, `partial_deltas`, `cost_usd` versus `tokens_only`, `structured_output`.

4. **Normalised `AgentEvent` schema plus `TranscriptSink`**.
   - **Event fields**: `session_id`, a monotonic `seq`, `item_id`, `parent_id` (sub-agent or tool), `kind`
     (`message | thought | tool_call | tool_result | permission_request | status | usage | error | result`), payload,
     `raw` (the original line, for audit and re-parsing).
   - **Durability**: persist completed items durably, append-only and idempotent on `(session_id, seq)`. Deltas go to
     an ephemeral channel and are never stored, as in Managed Agents. The sink is the source of truth for replay,
     because the CLI's own session files die with the box.
   - **Fit**: this replaces "progress through a file" with a typed stream, which the transcript actor already consumes.

5. **`EgressPolicy`**.
   - **Rules**: default deny; rules by hostname or wildcard, CIDR, port and optionally HTTP method.
   - **Scope**: rules apply **per step** (setup versus agent versus verify) and can change at runtime.
   - **Enforcement**: outside the box (the proxy on the isolated network is the only route out); DNS is resolved by the
     proxy.
   - **Visibility**: emit a decision log, with blocked hosts surfaced as events.
   - **Strength levels**: `connect_only` (SNI) versus `tls_terminate` (needs a CA injected into the box).

6. **`SecretBroker` / `CredentialInjector`**.
   - **Mechanism**: map placeholder → secret, scoped to destination host(s) and step, injected by the proxy (header or
     basic-auth).
   - **Guarantees**: the real value never enters the box; credentials can be revoked or rotated mid-session.
   - **Fallback**: "secret only during setup, removed before the agent", for tools that cannot use a proxy.

7. **`LlmGateway`**.
   - **Mechanism**: a special broker that sets base URLs for the harness and gives each job a virtual key.
   - **Enforcement**: token and cost budget, model allowlist, and usage metering that feeds `usage` events.
   - **On budget exhaustion**: pause the session as resumable (Managed Agents' `budget_reached`), do not kill it.

8. **`ToolProvider` / MCP gateway**.
   - **Mechanism**: one MCP endpoint per sandbox, served from outside the box, plus per-session server and tool
     allowlists.
   - **Secrets**: kept host-side; pre- and post-call hooks for policy and redaction.
   - **Session start**: the host passes the endpoint the way ACP passes `mcpServers` in `session/new`.
   - **Network**: egress policy must allow only the gateway, not the upstream MCP hosts.

9. **`ApprovalGate`** and **`Limits`**.
   - **ApprovalGate**: a permission request becomes a **durable pending state** with an ID and a timeout policy
     (auto-deny, escalate, wait). Decisions are `allow`, `allow_for_session`, `deny`, `deny_and_interrupt`, with
     optional rewritten input.
   - **Limits**: wall clock, idle, turns, cost, CPU, memory, PIDs, disk. Each yields a typed stop reason.
   - **Observability**: OTel GenAI spans (`invoke_agent`, `execute_tool`) with the job ID as trace context.

**Plus `InstructionSource`.** A small seam that writes `AGENTS.md`/`CLAUDE.md`, `SKILL.md` folders and managed
settings into the workspace before the agent starts. It should be able to ignore repo-level settings when the repo is
untrusted.

**Things to keep out of the generic core.** Memory snapshots, branching and warm pools vary too much between providers,
so make them optional capabilities. Screen-scraping adapters (AgentAPI style) are a last resort. Prefer ACP or the
CLIs' JSON modes.
