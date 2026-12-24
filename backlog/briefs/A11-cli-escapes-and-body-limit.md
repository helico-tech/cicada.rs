# A11 — The command line escapes stored text; `serve` gets a body limit

Source: audit 2026-12-24, findings 7 and 9. Confirmed by reading; not run.

## 1. Stored text can drive the operator's terminal

`table()` in `crates/cicada-app/src/output.rs:70-156` prints cells as they are. `escaped()` is applied to three
fields only: hostname, version and label (`output.rs:205-226`, `:300-320`). Message ids, message types, node ids and
error text are printed raw. The server accepts an id with escape sequences in it: `field` rejects only a length over
200 and NUL (`crates/cicada/src/runtime/limits.rs:277-286`), and `MessageId::new` only a blank id. So
`get messages` can be made to erase or forge rows, and a handler's error that repeats its input does the same.

**Change.** Escape control characters once, inside `table()`, for every cell, and delete the calls for single
fields. Do the same for every other place where human output prints stored text (`describe`, the lines `send` and
`retry` print). JSON output stays as it is: it is already escaped by its encoding.

## 2. A report over 1 MiB from a worker over HTTP fails its turn five times

`routes()` in `crates/cicada-app/src/node.rs:676-692` always calls `actor_api(system.clone())`, with the default
`DEFAULT_MAX_REQUEST_BODY_BYTES = 1 << 20` (`crates/cicada-axum/src/lib.rs:141`). `serve` has no setting for it,
though `docs/operations.md` says to size it for a whole turn. A larger completion gets a 413; the worker treats it
as invalid and abandons the turn (`crates/cicada-client/src/turns.rs:78-90`, `runtime/executor.rs:1030-1050`); the
handler runs again when the lease ends, five times, and then the message fails.

**Change.** One setting of `serve`, `--max-body <bytes>` with `CICADA_MAX_BODY`, passed to `actor_api_with`. The
default stays 1 MiB. Regenerate `docs/reference/cli.md`.

## Done when

- [ ] A test of the output: a message id that holds `ESC [ 2 J` is printed with the escape made visible, in a table
      and in `describe`.
- [ ] A test: the JSON output of the same listing holds the id unchanged.
- [ ] A test of `serve`: with `--max-body` raised, a body of 2 MiB is accepted on a route that takes one; without
      it, the answer is 413.
- [ ] `docs/operations.md` names the setting where it tells the reader to size the limit.

## Check

```sh
cargo test -p cicada-app --all-features
CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui cli_reference && git diff --stat docs/reference/cli.md
```

## Out of scope

What a worker does when a completion is refused as too large. The terminal UI's own drawing.
