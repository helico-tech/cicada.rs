# D03 — The command line finds a local node; `send` can wait and create

Source: developer-experience review, 2026-12-24.

## Problem

- Every operator command needs a server: `--server`, `CICADA_SERVER` or a context. With none it stops with
  `no server: pass --server, set CICADA_SERVER, or add a context …` (`crates/cicada-app/src/config.rs:158-183`).
  With a dev node on `127.0.0.1:8080` that is one more thing to export.
- `send` (`SendArgs`, `crates/cicada-app/src/cli.rs:372-397`; run at `src/operator.rs:96-114`) prints
  `message <id> sent` and returns. To see what the handler did, the developer runs two more commands.
- A send to an actor that does not exist needs a `create` first.

## Change

1. When nothing names a server, the commands use `http://127.0.0.1:8080`. When that does not answer, the error says
   so and names both ways out: start a node with `<bin> dev`, or pass `--server`. A configured server that does not
   answer keeps today's error.
2. `send --wait[=<duration>]` (default 30 s): after sending, wait for the message's outcome and print it: done, or
   failed with its reason. The exit code is non-zero for a failed message and for a timeout.
3. `send --create[=<json state>]` (default `{}`): create the actor with that state first when it does not exist. An
   actor that exists is left as it is.

## Done when

- [x] A test: with no server configured and a node on the default address, `get actors` works.
- [x] A test: with no server configured and nothing listening, the error names `dev` and `--server`.
      Decided in review: there is no `dev` before D02, so the error names the app's `serve`; D02 changes it to `dev`
      (`run_or_at` in `src/operator.rs`, its test, and `docs/guide/app.md`, Server and credentials).
- [x] A test: `send --wait` prints the outcome of a message that ends done, and exits non-zero with the reason for
      one whose handler fails.
- [x] A test: `send --wait=1s` to an actor whose mailbox is paused exits non-zero and says it timed out.
- [x] A test: `send --create='{"total":0}'` to an absent actor creates it and delivers the message; a second call
      leaves the state alone.
- [x] `docs/reference/cli.md` is regenerated, and `docs/guide/app.md` shows the short form.

## Check

```sh
cargo test -p cicada-app --all-features
CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui cli_reference
```

## Out of scope

Creating on a send inside the library: K01.
