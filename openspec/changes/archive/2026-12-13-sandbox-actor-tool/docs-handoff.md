# Docs handoff for sandbox-actor-tool

Version: 0.37.0, unreleased. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The ready-made app tool (ADR 0097, part 9). `cicada-agents` gains `ActorTools`, a `ToolProvider` whose tools are
answered by actors, so an app offers a tool to its agents by writing an actor instead of a `ToolProvider`. New public
items: `ActorTools` (`new`, `inbox`, `tool`), `ToolReply` (`Result { value }`, `Error { message }`), and the ready-made
inbox type `cicada.tool-inbox`: `ToolInbox` (its ref), `ToolInboxActor`, `ToolInboxMsg` (`result`, `error`, `expire`)
and `ToolInboxState` (`reply`). Its contract is the generated reference
`docs/reference/contracts/cicada.tool-inbox.json`.
Nothing changes for a host that does not use it.

- **A tool.** `ActorTools::new(system).tool(def, limit, closure)`: the closure gets the `ToolCall` and a
  `ReplyRoute<ToolReply>` and gives the target, any `ActorRef`, with its message, or a `ToolError` that the agent gets
  as it is (nothing is then created or sent). `.tool` answers `Err` for a limit under 1 second or over 110 seconds
  (below the door's 120 seconds per call) and for a name added twice.
- **A call.** Per call: an inbox `cicada.tool-inbox/<random key>` is created, sent `expire` delayed by the limit and ten
  minutes, then the target gets its message. The call reads the inbox every 200 ms. A `{"type": "result", "value": …}`
  reply is the tool's value; a `{"type": "error", "message": "…"}` reply is a tool error with that text; no reply
  within the limit is the tool error `no answer came within 30 seconds` (the limit in seconds).
- **Errors.** A create or send that fails is a tool error naming the step, such as `the tool lookup could not send its
  message to shop.order-desk/desk; see the node's log`; the cause (the runtime's or store's text) is only logged. An
  inbox whose `expire` cannot be sent is deleted, logged, and the call answers `the tool lookup could not start its
  call; see the node's log`.
- **The inbox's life.** It keeps the first reply and ignores later ones, and stops itself at `expire`. A reply after
  the limit does not change the call's answer: when it is the inbox's first it is kept in its state, but nothing reads
  it, as the call has ended. A reply after `expire` is a send to an absent actor, which fails the replying turn.
- **Twice.** An agent that asks again after a limit sends a second message with a second inbox.

Proven by `crates/cicada-agents/tests/actor_tools.rs` (`a_reply_is_the_tools_value`,
`an_error_reply_is_a_tool_error_with_its_text`, `no_reply_ends_at_the_limit_and_the_inbox_stops_ten_minutes_later`,
`a_second_and_a_late_reply_land_in_the_inbox_and_change_nothing`, `a_reply_after_the_expiry_fails_the_targets_turn`,
`an_inbox_without_its_expiry_is_deleted_and_the_call_fails`, `a_closures_error_reaches_the_agent_and_sends_nothing`,
`a_failing_target_send_is_a_tool_error_without_its_cause`, `a_bad_limit_and_a_name_added_twice_are_refused`,
`the_inbox_keeps_its_first_reply_and_stops_at_expire`, `the_inbox_contract_matches_its_reference`), the rustdoc
example of `ActorTools`, and the step `the_apps_tools_go_through_its_doors_mcp` of `AgentRunDockerTest`, whose app
tools are now an `ActorTools` with a desk actor (`echo` answered, `lookup` an error reply).

## 1. An actor as a tool

**Where.** `docs/guide/agents.md`, the section that covers the app's own tools (`ToolProvider`, `tools_router`), as a
new subsection such as `An actor as a tool`.
**Text.** Instead of implementing `ToolProvider`, a host can give `tools_router` an `ActorTools`, whose tools are
messages to actors. Each tool has a definition, a time limit of 1 to 110 seconds, and a closure that builds the
target's message from the call, with the reply route it is given. The target answers through that route with
`ToolReply::Result { value }` or `ToolReply::Error { message }`. Host the inbox type on every node that runs turns:
`.host(ActorTools::inbox())`. The Rust block can be the rustdoc example of `ActorTools` in
`crates/cicada-agents/src/actor_tools.rs` (the order desk with `lookup`), with the target's side:

```rust
// In the desk's handler.
DeskMsg::Lookup { input, reply } => {
    let value = json!({"status": "shipped", "id": input["id"]});
    reply.send(turn, &ToolReply::Result { value }).await?;
}
```

and the host's side, inside `App::http`'s closure:

```rust
let tools = ActorTools::new(system.clone()).tool(def, Duration::from_secs(30), closure)?;
router.merge(runs.tools_router(Arc::new(tools), "app-tools"))
```

**Caveats.**
- Without `.host(ActorTools::inbox())` the inbox's type is not registered, every call is a tool error (`could not
  create its inbox`) and the cause is logged.
- The inbox lives for the limit and ten minutes, then stops itself. A target whose reply may come later than that, or
  whose work must stand when the reply fails, commits its work and replies from a turn of its own (a message to
  itself), as a reply to a stopped inbox fails the whole turn that sends it. The `ReplyRoute::send` rustdoc says the
  same for any caller that may be gone.
- A call may arrive twice: an agent whose call ran past its limit may ask again, which is a second message with a
  second inbox while the first may still run. Keep the target's effect safe to repeat, for example by a key the input
  carries; `ToolCall.run` comes along for that.
- Agents never see the store's or runtime's error text; look in the node's log for the cause of a tool error that
  says "see the node's log".
- A run's end counts a target's error reply as a call of the tool, not among its `errors`: those are the door's own
  failures (`ToolCalls.errors`), and the error reply is the app's answer.
- The call holds the HTTP request open while it waits; the door's own limit per call is 120 seconds, so a tool's limit
  stays at 110 at most.

## 2. The list of ready-made types

**Where.** Wherever the guides name the ready-made types: the table at the top of `docs/guide/actors.md` (`Which
actor`), and the `cicada-actors` row of the crate table of `docs/architecture.md` if `cicada-agents`' row lists its
types.
**Text.** `cicada.tool-inbox` (`ToolInboxActor`, in `cicada-agents`): the inbox of one tool call of `ActorTools`; it
keeps the first reply and stops itself at its expiry. Its contract is
`docs/reference/contracts/cicada.tool-inbox.json`. It is not in `cicada-actors`, so a host of only the layer-3 actors
does not register it.
**Caveats.** Hosts and operators do not send to it themselves; `expire` is `ActorTools`' own.

## 3. AGENTS.md's map

**Where.** `AGENTS.md`, the `crates/cicada-agents` row of `Map`.
**Text.** Add `actor_tools` (`ActorTools`, `ToolReply`, the inbox `cicada.tool-inbox` with `ToolInboxActor`), and
`tests/actor_tools.rs`, with the inbox's contract drift test against `docs/reference/contracts`.

## Blocking

None.

## Status

Base: `main` at `bbf66653`, onto which the change loop rebased the branch; the checks below ran on the earlier base
`a83dbfea`. Ran, all passing: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
`cargo test --workspace` (5255 passed, 0 failed; PostgreSQL tests skipped, `CICADA_PG_URL` unset);
`RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`; `bash scripts/ci/feature-builds.sh`; `openspec
validate sandbox-actor-tool --strict`; `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e`
(12 passed, 0 failed, on the second run; the first run failed the known door-start flake in
`a_claude_code_runs_door_answers_on_its_run_network_only` and this change's step on a wrong expected error count,
fixed in the test). All prose above is proposed text; none is written.
