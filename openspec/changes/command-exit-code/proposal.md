# Proposal

## Why

A host command may report its outcome on standard output and still exit non-zero: Factory's `factory run` prints a
failed or cancelled run and exits 1, with nothing on standard error. Under `App::command` an `Err` always prints
`error: …` and exits 1, so a command cannot exit non-zero without an error line, nor with another code. Factory
found it on 0.32.0; the owner approved it on 2026-12-08 (L1).

## What Changes

- A public error value, such as `cicada_app::Exit(code)`, that a host command returns through its `anyhow::Error`;
  the binary exits with that code and prints nothing. Every other error stays as it is.

## To decide

- The name and the type of the code (`u8`, or `std::process::ExitCode`, which cannot be read back).
- Whether a code of 0 is allowed, and whether the value is found only at the top of the error or anywhere in its
  chain of causes.
- Whether built-in commands can see it (they cannot return it today).

## Out of scope

- Changing the result type of the closure of `App::command`, which would break hosts.

## Order

After `command-default-token`. Before `log-empty-rust-log`.

## Impact

Crates: cicada-app.

Additive public API of `cicada-app`, for 0.32.1. The app guide through the handoff.
