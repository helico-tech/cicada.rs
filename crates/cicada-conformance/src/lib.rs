//! The referee of a worker over HTTP: it serves the lease routes, type registration and the actor API on the wire
//! format of `cicada::api`, starts the worker under test once per scenario, records every call with its time and judges
//! the record against the rules W1–W12 of ADR 0089, for the conformance app of `fixtures/worker.json`.

pub mod launcher;
pub mod record;
mod server;
