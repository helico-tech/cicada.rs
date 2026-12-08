# Docs handoff for command-exit-code

Built with `command-default-token` (ADR 0083: its design and tasks cover this change).

Version: 0.32.1, with the other changes of that batch. Refresh the dependency pins of `docs/how-to/install.md` once it
is published.

## What changed

- `cicada_app::Exit(pub u8)`, a public error type next to `AppError`: `Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`,
  `Display` (`exit code 3`) and `std::error::Error`. A host command of `App::command` returns it as
  `return Err(Exit(1).into())` or `Err(Exit(1))?`.
- When the host command's error is an `Exit` itself (the outermost error), `App::run` and `App::run_async` print no
  `error:` line and return its code as their exit code. Standard output is flushed as usual when `main` returns (no
  `std::process::exit`).
- `run_with` gives `Err(AppError::Failed(_))` whose `AppError::exit_code()` is the code, and writes nothing to its
  output for it.
- A code of 0 is allowed (the binary exits 0). 2 is the host's choice, though it means a usage error elsewhere.
- Not found, so an ordinary error (`error: …` with every message, exit code 1): an `Exit` under `.context(…)`, in the
  `source()` chain of the host's own error, wrapped by `anyhow::Error::msg(Exit(1))`, or boxed.
- Host commands only: an `Exit` from a start hook, the function of `App::tokens_with` or of `App::node_config_for` is
  an ordinary error (`error: exit code 4`, exit code 1). An `Exit` from a task of `App::task` is handled as any other
  task error: before the stop it fails the command with `task <name> ended before the stop: exit code 4` (exit code 1),
  after the stop it is logged as a warning. Built-in commands never give one.
- `AppError` gains no variant.

Proof: `a_host_command_s_exit_gives_its_code_only_when_it_is_the_outermost_error` and
`an_exit_from_other_host_code_is_an_ordinary_error` in `crates/cicada-app/tests/cli.rs`;
`run_prints_no_error_line_for_a_host_command_s_exit_only` in `crates/cicada-app/src/lib.rs`; the doc example of
`Exit` (`no_run`).

## 1. A host command's own exit code

**Where.** `docs/guide/app.md`, `Commands of the host`, the bullet **Exit codes.**

**Text.** Replace with: `Ok` exits 0; `Err` exits 1, printed as `error: …`; arguments the type refuses are a usage
error, 2, and `run` is not called. A panic propagates. From 0.32.1 a command that reports its outcome on standard
output and still exits non-zero returns `cicada_app::Exit(code)`: `Err(Exit(1).into())` or `Err(Exit(1))?` ends the
binary with that code and prints nothing on standard error. `run_with` gives `Err(AppError::Failed(_))` whose
`exit_code()` is the code. From the rustdoc of `Exit` (a `no_run` doc example of `cicada-app`, not a guide doctest):

```rust
cicada_app::App::new()
    .command("run", "Run a task file", |_: RunArgs, _ctx| async move {
        println!("the run failed");
        Err(cicada_app::Exit(1).into())
    })
    .run()
```

**Caveats.** Only the outermost error counts: `.context("…")` on an `Exit`, an error of the host's whose `source()` is
an `Exit`, `anyhow::Error::msg(Exit(1))` and a boxed `Exit` are ordinary errors (`error: …`, exit 1), so the host's
words are never swallowed. Only host commands: an `Exit` from `App::on_start`, `App::tokens_with` or
`App::node_config_for` is an ordinary error, and one from `App::task` is handled as any other task error (as the
guide's worker section already says for a task that ends early). A code of 0 is allowed; 2 reads as a usage error to
callers.

## Blocking

None.

## Status

Ran `cargo test -p cicada-app --all-features`, `cargo test -p cicada-examples --test docs`, `--doc` and `--test skill`
(see the batch report). The texts above are proposed; no prose is written.
