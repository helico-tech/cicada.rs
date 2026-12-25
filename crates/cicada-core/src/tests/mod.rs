//! The tests that need the store trait, which is private to this crate: the store conformance suite, the tests of
//! the SQLite and PostgreSQL stores, the randomised tests and the runtime tests that inject faults or write to a
//! store directly. The tests that need only the public API are in `tests/` and in the other crates.

mod added_column;
mod change_feed;
pub(crate) mod conformance;
mod fuzz;
pub(crate) mod postgres;
pub(crate) mod projection_fixture;
mod projection_reads;
mod retry_policy;
pub(crate) mod runtime;
pub(crate) mod sqlite;
mod store_support;

/// A claim owner for store calls about unpinned actors, which every owner may claim (ADR 0052).
pub(crate) fn owner() -> crate::store::NodeId {
    crate::store::NodeId::new("owner").expect("a valid node id")
}

/// `types`, each with the contract hash `hash`: what a claimer of that contract gives a claim (ADR 0100).
pub(crate) fn hashed(
    types: impl IntoIterator<Item = crate::address::TypeName>,
    hash: &str,
) -> std::collections::BTreeMap<crate::address::TypeName, String> {
    types.into_iter().map(|t| (t, hash.to_owned())).collect()
}

/// `types` with the hashes `store` registers them with, as a node of the registered contracts claims them.
pub(crate) async fn registered(
    store: &dyn crate::store::Backend,
    types: impl IntoIterator<Item = crate::address::TypeName>,
) -> std::collections::BTreeMap<crate::address::TypeName, String> {
    let wanted: std::collections::BTreeSet<_> = types.into_iter().collect();
    let defs = store.list_types().await.expect("the registered types");
    defs.into_iter().filter(|d| wanted.contains(&d.name)).map(|d| (d.name, d.contract_hash)).collect()
}

/// The type of `A` with the hash of its contract, as a node of that contract claims it.
pub(crate) fn hashes_of<A: crate::Actor>() -> std::collections::BTreeMap<crate::address::TypeName, String> {
    let contract = crate::actor::contract_of::<A>().expect("a valid actor");
    std::collections::BTreeMap::from([(contract.type_name().clone(), contract.hash().to_owned())])
}
