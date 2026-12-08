# Docs handoff for log-empty-rust-log

Built with `command-default-token` (ADR 0083: its design and tasks cover this change).

Version: 0.32.1, with the other changes of that batch. Refresh the dependency pins of `docs/how-to/install.md` once it
is published.

## What changed

- The logging that `App::run` and `App::run_async` set up for `serve` and `worker`: a `RUST_LOG` that is empty or only
  spaces counts as unset. The host's directives of `App::log_default` apply when they parse, else `info,sqlx=warn`.
- This also holds without `log_default`: a node started with `RUST_LOG=` now logs at the default instead of not at
  all (tracing-subscriber parses an empty filter into one that lets nothing through).
- Blank directives of `App::log_default("")` count as none too: the default applies. They are still not refused.
- A node that should log nothing sets `RUST_LOG=off`.
- This reverses the 0.32.0 rule "a blank `RUST_LOG` parses, so it wins". The cap on `bollard` and the check of bad
  host directives are unchanged.

Proof: `the_run_filter_takes_rust_log_else_the_host_s_directives_else_the_default` in
`crates/cicada-app/src/logging.rs` (`Some("")` and `Some("  ")` with and without the host's directives, and blank host
directives).

## 1. A blank RUST_LOG

**Where.** `docs/guide/app.md`, `Settings`, the paragraph that starts "See [configuration defaults]", the sentence "A
`RUST_LOG` that parses wins, a blank one too."

**Text.** Replace with: "A `RUST_LOG` that parses wins; from 0.32.1 an empty or blank one counts as unset, so the
host's directives or the default apply (set `RUST_LOG=off` for no logs). Blank directives of `App::log_default` count
as none." Also "When it is unset or does not parse" becomes "When it is unset, blank or does not parse".

**Caveats.** Before 0.32.1, `RUST_LOG=` silenced `serve` and `worker` completely. `docs/operations.md` mentions
`RUST_LOG` only for the `bollard` cap and embedded hosts (around the headings that cover logging); it needs no change
unless the docs session wants the blank rule there too.

## Blocking

None.

## Status

Ran `cargo test -p cicada-app --all-features`, `cargo test -p cicada-examples --test docs`, `--doc` and `--test skill`
(see the batch report). The texts above are proposed; no prose is written.
