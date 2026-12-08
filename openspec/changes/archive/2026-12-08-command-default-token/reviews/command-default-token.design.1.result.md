Verdict: not yet

## Blocking

1. **`Exit` outside host commands contradicts three specs that stay.** Decision 8 and the ADDED requirement ("other host code whose error `run_with` reports") let an `Exit` from any host code exit silently with its code. Three requirements in `openspec/specs/app` are not MODIFIED and still say exit 1 with the error printed: "The host chooses the node config after the types are known", "A worker over HTTP runs the start hooks and tasks" (a hook error exits 1) and "Only serve calls the host's token function" (an error of `f` exits 1). The code passes all three errors on unwrapped: `take_node_config` in `lib.rs`, `run_hooks` and `start` in `node.rs`, and `tokens.rs:62`. So an `Exit` would reach the top in each one. Decision 8 is also wrong about tasks: `node.rs:289` wraps a task's error with `e.context("task … ended before the stop")`, so it exits 1.
   Fix: MODIFY those three requirements (add "unless it is an `Exit`", with a scenario each). In decision 8 and in the ADDED requirement, list the host code by name (on_start, node_config_for, tokens_with) and say that tasks exit 1. Add the app guide lines that say "exit code 1" for these (about lines 201, 317, 388) to the handoff.

## Notes

1. A patch can carry all four: `AppError` gets no new variant, and every addition is new API.
2. The default token replaces a context's own `Authorization` header (`Target::headers` uses `insert`). The cli spec says the context's headers go with every request. Decide whether such a header counts as a token, or add a scenario.
3. Ways the token can leave the machine that the rustdoc does not name. reqwest 0.13.5 sends loopback requests through `HTTP_PROXY`/`ALL_PROXY` unless `NO_PROXY` names the host. Also, `server()` and `client()` each read the config file again. Add one rustdoc line about proxies.
4. A scratch probe on anyhow 1.0.105 confirms the top-only rule. `.into()`, `?`, `anyhow!` and `Error::new` are found at the top. `.context()` and a `source()` chain are not, and the printed line is `the run failed: exit code 3`. `Error::msg(Exit)` and a boxed `Exit` are not found either: worth a rustdoc line. The "Deeper in the chain" scenario should say the line ends with `: exit code 3`. The requirement's "print nothing" should say "no `error:` line", because `serve` logs to stdout.
5. Name two changes in the CHANGELOG. `RUST_LOG=` no longer silences a node (use `off`). A host with a shadowing alias now fails to start. Also, `log_default("")` still parses and silences the node.

## Questions

None.

## Not checked

No build or tests. Only `openspec validate --strict` ran, and it passed for all four. I did not check tracing-subscriber's blank parsing, or clap in a release build.
