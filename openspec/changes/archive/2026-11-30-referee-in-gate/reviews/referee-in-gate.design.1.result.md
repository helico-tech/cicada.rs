Verdict: not yet

Blocking

1. Design decision 2: the test depends on the developer's environment. `worker` picks the store when `CICADA_STORE` is set, even if `CICADA_SERVER` is also set (`settings.rs` `worker_mode`). A binary with no store feature then fails. `CICADA_CONTEXT`, or a `current-context` in `~/.config/cicada/config.toml`, is still resolved (`config::resolve`): a missing context is an error, and the context's headers are added. `CICADA_TYPES`, `CICADA_CONCURRENCY`, `CICADA_POLL_INTERVAL` and `CICADA_MAX_TURN` leak through too. Fix: run the test through the command launcher with `exec env -i CICADA_SERVER="$CICADA_SERVER" CICADA_TOKEN="$CICADA_TOKEN" CICADA_NODE_ID="$CICADA_NODE_ID" CICADA_CONFIG=<missing path> <bin> worker --shutdown-grace-period 2s`. The doc command for authors needs the same care, or at least `--server "$CICADA_SERVER"`.
2. Design decision 3: "public only to the crate's binaries and tests" cannot be written in Rust. A `[[bin]]` and `tests/` see only `pub` items of the library. Pick one: a `pub` `#[doc(hidden)]` module, or one file pulled into both with `#[path]`.

Notes

- Checked, and it works: an `App` worker over HTTP reads the three variables, uses a client with no redirects, lists types, registers them, runs `on_start` with `HttpActorApi` (ADR 0088) and stops on SIGTERM (`node::http_worker`, `lib.rs` `shutdown_signal`). `--shutdown-grace-period` / `CICADA_SHUTDOWN_GRACE_PERIOD` exists in HTTP mode. `CARGO_BIN_EXE_cicada-conformance-app` is set for a second `[[bin]]` of the same package in integration tests.
- The reason for the 2 s grace is wrong. With the default 30 s, the turn in `stop-during-sleep` still ends about 1 s after the stop. Pass the grace as a flag, not through the process environment (`set_var` is unsafe in edition 2024).
- Decision 2 says "The proposal said a gate check", but the edited proposal no longer says that. Its "To decide" list still names a `gate-policy.json` entry.
- A bin cannot have its own dependencies, so the whole crate (and `cargo install`) gains `cicada-app`. Name this in conformance-referee's dependency list.
- Docs handoff: the `AGENTS.md` map row should name the second binary.

Questions

- Should the in-process self-test stay once this test exists? Together they add about 60 s of real time.

Not checked

- That the fixture's contract hash equals the schemars contract of the Rust type. Nothing was built or run.
