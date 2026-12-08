Verdict: not yet

## Blocking

1. **The host's `about` is overwritten.** Decision 1 builds `C::augment_args(Command::new(name).about(about))`. clap's derive applies the struct's doc comment (`about`, `long_about`) and `#[command(...)]` attributes after the arguments (clap_derive 4.6.9, `final_top_level_methods`). A documented `RunArgs` replaces `about` in the top help and `run --help`, against "The help lists it". `#[command(name = ...)]` renames the command after the clash check. Fix: set the name and `about` after `augment_args`. Decide whether the doc comment stays as the long help.
2. **Deltas only add, but existing specs are contradicted.** In `openspec/specs/app`: "`serve` requires auth..." allows "only" `App::tokens`, `host_auth` or `--no-auth`. "`serve` checks scoped bearer tokens" says the last `App::tokens` call wins. "A binary without types has only the operator commands" stops being true. Make these MODIFIED requirements.

## Notes

- After this, a new built-in command breaks every host that uses its name: the binary exits 2, `serve` included. Name this, so later changes list it as a break.
- Decision 6: are `C`'s own subcommands checked? By its own reason, `-h`/`--help` and `-V`/`--version` clash too: include or exclude them on purpose.
- In the app-host-command delta, "`run` SHALL set up no logging": `run` is also the host's closure. Write `App::run`/`run_async`.
- "After the built-in commands": clap lists `help` last. Say "before `help`".
- `refuse_flags` adds "it prints no results, only its log" outside `serve`. That is wrong for a host command.

## Questions for the owner

- Q1: Does Factory's `run` take its own `-o`, `--server`, `--token` or `--context` today? Decision 6 refuses them.

## Not checked

- Factory's source: the local `cicada-code-factory` is on 0.20.4 and has no `run`.
- Nothing compiled or run except `openspec validate --strict` (both valid). I read clap's handling of global flags and doc comments in its source and did not try it.
