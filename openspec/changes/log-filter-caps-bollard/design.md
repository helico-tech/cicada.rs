# Design

bollard logs request bodies, secret environment included, at `debug` under the target `bollard`. This change caps
that target at `info` in the filter `App::run` installs, and gives hosts with their own subscriber the same filter.
The owner chose a hard cap (C1) on 2026-12-02; the rest are my picks.

## Decisions

1. **A hard cap, not a directive.** `bollard=info` appended to the directives loses to a more specific directive
   (`bollard::docker=debug`) and to span directives (`[run]=debug`), which enable events in a span of any target.
   So the cap is a second filter, combined with the `EnvFilter` by `FilterExt::and`: it refuses every callsite whose
   target is `bollard` or starts with `bollard::` and whose level is more verbose than `INFO`. Not taken: the
   directive alone (not a cap); parsing and rewriting the directives (misses span directives).
2. **Shape:** `pub fn log_filter<S>(directives: &str) -> Result<impl Filter<S> + Send + Sync + 'static,
   tracing_subscriber::filter::ParseError>` where `S: Subscriber + for<'a> LookupSpan<'a>`, at the crate root. A
   per-layer filter, so a host writes
   `registry().with(fmt::layer().with_filter(cicada_app::log_filter("debug")?)).init()`. Its rustdoc says that each
   layer that writes needs it, and that the cap cannot be lifted. Not taken: a named `LogFilter` type (more code for
   the same use); a global `Layer` (a host's other layers would bypass it the same way).
3. **The cap reports `max_level_hint` `Some(TRACE)`**, so `FilterExt::and` (which drops the hint when either side has
   none) keeps the `EnvFilter`'s hint for other targets. The cap matches `bollard` exactly or the prefix `bollard::`,
   so a target such as `bollardx` is not capped. Not taken: `Targets` (prefix match, so it caps `bollardx` too);
   a bare `filter_fn` (no hint).
4. **`init_logging`** builds `registry().with(fmt::layer().with_ansi(..).with_filter(..))` from `RUST_LOG`, falling
   back to `info,sqlx=warn` when `RUST_LOG` is missing or does not parse, as today, through a private function that
   a unit test checks. It keeps `SubscriberInitExt::try_init`, which installs `LogTracer`: bollard logs through the
   `log` crate, and its records reach the filter with their own target (`bollard::docker`). Output stays the same.
5. **A public dependency on `tracing-subscriber` 0.3** (`Filter`, `ParseError`, `LookupSpan`): `cicada-app` already
   depends on it (`registry` comes with its default features), and a host that installs a subscriber has it too.

## Tests

In `cicada-app`, with a test subscriber that records what reaches the layer (`with_default`, no global state):
`log_filter("debug")` and `log_filter("trace,bollard=trace,bollard::docker=trace")` let `info` of `bollard` through and
drop `debug` and `trace` of `bollard` and `bollard::docker`; a span directive `[s]=trace` does not enable a `bollard`
debug event inside span `s`; `debug` of another target passes with `log_filter("debug")`; a bad directive is an
`Err`. The path that leaks: a `debug` `log::Record` of target `bollard::docker` sent through
`tracing_log::format_trace` inside `with_default` does not reach the layer, an `info` one does (`log` and
`tracing-log` as dev-dependencies). A unit test that the private filter function of `init_logging` drops a `bollard`
debug event for `RUST_LOG=debug` and for a `RUST_LOG` that does not parse.

## Docs this breaks

None. The handoff asks the containers guide's "Keep secrets out of logs" to say the filter of `App::run` caps
`bollard` at `info`, and that a host with its own subscriber uses `cicada_app::log_filter` on each layer; and the app
guide's logging line (about line 156) to name `log_filter`; and `docs/operations.md` (about line 215, keep bollard at
info, and the Logs section about line 317) to say the cap is built in. The builder names the cap in the rustdoc of
`App::run` (`lib.rs`, about lines 309-311).

## Review

Design review 1: ready. Taken: the `log` path test and `try_init` (bollard logs through `log`); the cap's hint
`Some(TRACE)` and exact matching; the two places in `operations.md` and the `App::run` rustdoc; a scenario for
`App::run`'s logging; the `registry` feature is there already.
