//! Tests of the PostgreSQL store beyond the conformance suite, against the database of `CICADA_PG_URL`; skipped when
//! it is unset.

pub(crate) mod common;
pub(crate) mod connect;

mod changes;
mod robustness;
mod runtime;
mod store;
mod sweep;
