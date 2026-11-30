//! `cicada-conformance-app`: the reference worker for the referee, an `App` that hosts the conformance app of
//! `fixtures/worker.json` and runs its start-up steps. Try it with
//! `cicada-conformance --command 'cicada-conformance-app worker --server "$CICADA_SERVER"'`.

use std::process::ExitCode;

use cicada_conformance::app::{Probe, start};

fn main() -> ExitCode {
    cicada_app::App::new().host(Probe::default()).on_start(start).version(env!("CARGO_PKG_VERSION")).run()
}
