## ADDED Requirements

### Requirement: Logs never hold bollard's request bodies

`cicada_app::log_filter` SHALL combine the `EnvFilter` of its directives with a cap that refuses every event and span
of the target `bollard` or `bollard::…` more verbose than `info`, whatever the directives say. The logging of
`App::run` SHALL use it.

#### Scenario: Debug everywhere

- **WHEN** a layer uses `log_filter("debug")`
- **THEN** a `debug` event of another target reaches it, an `info` event of `bollard` reaches it, and a `debug` event
  of `bollard` does not

#### Scenario: Directives that ask for bollard

- **WHEN** a layer uses `log_filter("trace,bollard=trace,bollard::docker=trace")`, or `log_filter("[s]=trace")`
- **THEN** no `debug` or `trace` event of `bollard` or `bollard::docker` reaches it, also inside the span `s`

#### Scenario: A bad directive

- **WHEN** `log_filter` gets a directive that does not parse
- **THEN** it returns an error

#### Scenario: A record of the log crate

- **WHEN** a `debug` record of the `log` crate with target `bollard::docker` reaches a layer with `log_filter("debug")`
  through the `log` bridge
- **THEN** the layer does not get it, and an `info` record of that target reaches it

#### Scenario: The logging of `App::run`

- **WHEN** `RUST_LOG` is `debug`, or does not parse
- **THEN** the filter of `App::run`'s logging drops a `debug` event of `bollard`
