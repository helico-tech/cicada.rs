//! Projections (ADR 0102): rows an app shapes from its actors, kept current by the nodes that declare them, and read
//! in pages.
//!
//! A [`Projection`] is a function from one actor of its source types to any number of rows. It names those types, or
//! takes every registered type whose contract it knows what to do with ([`Projection::takes`]). A node with a store
//! that declares it ([`ActorSystemBuilder::project`](crate::runtime::ActorSystemBuilder::project), or `App::project` in
//! `cicada-app`) calls it soon after a commit changed a source actor, outside the turn, and replaces that actor's rows
//! in one transaction. A scan at start, after every [`Resync`](crate::ActorChange::Resync) and every 60 seconds finds
//! every actor whose rows were not made from its current snapshot, so a restart, a missed change and a new version are
//! the same case. An error for one actor keeps its old rows and is tried again after 1 second, doubling to 5 minutes.
//!
//! ```
//! use cicada::HandlerError;
//! use cicada::projection::{Projection, Rows, SourceActor};
//! use schemars::JsonSchema;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize, JsonSchema)]
//! struct FindingRow {
//!     repo: String,
//!     state: String,
//!     title: String,
//! }
//!
//! #[derive(Deserialize)]
//! struct Finding {
//!     id: String,
//!     severity: i64,
//!     state: String,
//!     title: String,
//! }
//!
//! #[derive(Deserialize)]
//! struct RepoState {
//!     name: String,
//!     findings: Vec<Finding>,
//! }
//!
//! struct CodeFindings;
//!
//! impl Projection for CodeFindings {
//!     const NAME: &'static str = "code-findings";
//!     const VERSION: u32 = 1; // raise it and the rows are built again
//!     const FILTERS: &'static [&'static str] = &["repo", "state"];
//!     type Row = FindingRow;
//!
//!     fn sources(&self) -> &[&str] {
//!         &["sigrid.repo"]
//!     }
//!
//!     async fn rows(&self, repo: &SourceActor) -> Result<Rows<FindingRow>, HandlerError> {
//!         let state: RepoState = serde_json::from_value(repo.state.clone())?;
//!         Ok(state.findings.iter().fold(Rows::new(), |rows, f| {
//!             let row = FindingRow { repo: state.name.clone(), state: f.state.clone(), title: f.title.clone() };
//!             rows.row(&f.id, f.severity, row)
//!         }))
//!     }
//! }
//! ```
//!
//! An app reads the rows with [`ActorSystem::rows`](crate::ActorSystem::rows), sees how each projection is doing
//! with [`ActorSystem::projections`](crate::ActorSystem::projections), and hears when to read again from
//! [`DeclaredProjection::changes`].

mod changes;
mod read;
mod runner;

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::future::Future;
use std::sync::Arc;

use futures::future::BoxFuture;
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::address::{ActorAddress, TypeName};
use crate::contract::Contract;
use crate::runtime::{ActorSystem, OpError};
use crate::store::projection::{self as stored, ProjectionRow};
pub use crate::store::projection::{StoredProjection, StoredProjectionVersion};
use crate::store::{ActorRecord, Store};
use crate::time::Timestamp;
use crate::turn::HandlerError;

pub(crate) use changes::Hub;
pub use changes::{ProjectionChange, ProjectionChanges};
pub use read::{ProjectedRow, RowCount, RowCounts, RowsError, RowsPage, RowsQuery};
#[cfg(feature = "testing")]
pub(crate) use runner::Halt;
pub(crate) use runner::{Runner, Work};

/// A list an app shapes from its actors: one function from an actor of the source types to any number of rows.
///
/// Every node with a store that declares it runs it, `worker --store` included, and the store refuses an older
/// result, so there is no lease: each such node repeats the work. So [`Self::rows`] reads only the actor and what
/// every node with a store can reach: a node that cannot reach a file fails that actor for good.
///
/// **Versions.** Raising [`Self::VERSION`] builds the rows of the new version beside the old ones, which reads serve
/// until the new version is complete. `VERSION` only rises: a node whose version is below a complete one stops and
/// writes nothing, so code rolled back to a lower version leaves the higher version's rows served and no longer
/// updated; roll back by raising `VERSION` again. Dropping a source type or changing [`Self::FILTERS`] without raising
/// `VERSION` leaves the rows already written as they are, as a scan reads only the source types of now.
///
/// **Rows.** A key is unique within its actor; the order is one `i64`, and a read sorts by it, then by source and
/// key. Each declared filter is a top-level field of the row's JSON: a string is its value, a missing field or `null`
/// gives none, and any other type is an error of that actor. A read decodes every row of the version it serves as
/// [`Self::Row`], also rows an older version of the code wrote: give a field added to `Row` `#[serde(default)]`, so
/// that old rows still decode until the new version is complete. Rows that are equal to the ones the actor has cost no
/// write of rows and send no hint, so give the same rows for the same content: no time of the call in them.
pub trait Projection: Send + Sync + Sized + 'static {
    /// The projection's name: 1 to 128 characters of `a-z`, `0-9`, `.`, `-` and `_` that start with a letter.
    const NAME: &'static str;
    /// The version of [`Self::rows`], from 1. Raise it when the rows it gives change, and they are built again.
    const VERSION: u32;
    /// The top-level string fields of a row that a read may filter on by equality: at most 8, each 1 to 64
    /// characters of `a-z`, `A-Z`, `0-9` and `_` that start with a letter.
    const FILTERS: &'static [&'static str];
    /// One row.
    type Row: Serialize + DeserializeOwned + JsonSchema + Send + 'static;

    /// The type names of the actors it is made from; none for a projection that only [`Self::takes`] types.
    fn sources(&self) -> &[&str];

    /// Whether the actors of a registered type are sources too, beside those of [`Self::sources`]: none by default. It
    /// sees the contract, whoever hosts the type, so a projection can take every type that has a certain message or
    /// state. Each scan asks it for every registered type, and the first change of an actor of a type registered since
    /// starts a scan at once. A type whose contract changes counts by its new contract from the next scan, within 60
    /// seconds; the rows of one that is no longer taken stay as they are, until its actors are deleted. Answer from the
    /// contract alone, so that every node takes the same types; a panic counts as `false`, and is logged once for each
    /// contract. A contract is no promise about each state: a [`Self::rows`] that fails for one actor keeps the version from completing.
    fn takes(&self, contract: &Contract) -> bool {
        let _ = contract;
        false
    }

    /// Those of [`Self::sources`] that another program hosts, such as a worker in another language: none by default.
    /// An `App` of `cicada-app` refuses to start with a source it does not host, as that is most often a mistyped name;
    /// it takes the ones named here. A node that hosts types logs at its start which of them the store does not know
    /// yet. A name that is not one of the sources fails the start.
    fn external_sources(&self) -> &[&str] {
        &[]
    }

    /// The rows of `actor`, which replace the rows its last call gave. Runs outside the turn, in a task of its own,
    /// for at most 60 seconds; an error, a panic or a time-out keeps the actor's old rows and is tried again later.
    fn rows(&self, actor: &SourceActor) -> impl Future<Output = Result<Rows<Self::Row>, HandlerError>> + Send;
}

/// The snapshot of a source actor that [`Projection::rows`] gets: what the store tracks of it, so that a scan finds
/// every change to it.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceActor {
    /// The actor.
    pub address: ActorAddress,
    /// Its state.
    pub state: Value,
    /// Its version.
    pub version: i64,
    /// Store time of its creation.
    pub created_at: Timestamp,
    /// The actor whose turn created it as a child; `None` for an independent actor.
    pub parent: Option<ActorAddress>,
    /// Its labels, fixed for its life.
    pub labels: BTreeMap<String, String>,
}

impl From<ActorRecord> for SourceActor {
    fn from(record: ActorRecord) -> Self {
        Self {
            address: record.address,
            state: record.state,
            version: record.version,
            created_at: record.created_at,
            parent: record.parent,
            labels: record.labels,
        }
    }
}

/// The rows of one actor, collected with [`Self::row`].
#[derive(Debug, Clone, PartialEq)]
pub struct Rows<R> {
    items: Vec<(String, i64, R)>,
}

impl<R> Default for Rows<R> {
    fn default() -> Self {
        Self { items: Vec::new() }
    }
}

impl<R> Rows<R> {
    /// No rows.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `row` under `key`, unique within its actor (1 to 256 bytes), at `ord` in the order of a read. A key given
    /// twice is an error of the actor. At most 10,000 rows of at most 64 KiB each, and 16 MiB together.
    pub fn row(mut self, key: impl Into<String>, ord: i64, row: R) -> Self {
        self.items.push((key.into(), ord, row));
        self
    }

    /// The number of rows.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// True when there are none.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// How a node's projection is doing, from [`ActorSystem::projections`](crate::ActorSystem::projections).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ProjectionStatus {
    /// Its name.
    pub name: String,
    /// The version this node declares.
    pub version: u32,
    /// The complete version reads serve, any node's; `None` while none is complete.
    pub served_version: Option<u32>,
    /// Building, complete or stopped.
    pub state: ProjectionState,
    /// The actors the last scan found behind.
    pub behind: u64,
    /// The actors whose last try failed.
    pub failing: u64,
    /// Up to 10 of them, in address order.
    pub failing_actors: Vec<FailingActor>,
    /// Store time of the end of the last scan; `None` before the first.
    pub last_scan_at: Option<Timestamp>,
    /// The type names of its sources, in order: those it names ([`Projection::sources`]) and those the last scan found
    /// that it takes ([`Projection::takes`]).
    pub sources: Vec<String>,
}

/// The state of a node's projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectionState {
    /// The node's version is not complete yet: reads serve an older one, or the rows built so far.
    Building,
    /// The node's version is complete and served.
    Complete,
    /// A higher version is complete: the node writes nothing more, as a newer node owns the projection now.
    Stopped,
}

/// An actor whose rows could not be made.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FailingActor {
    /// The actor.
    pub address: ActorAddress,
    /// Why its last try failed.
    pub error: String,
    /// Store time of its next try, about.
    pub next_try: Timestamp,
}

/// The answer of [`ActorSystem::remove_projection`](crate::ActorSystem::remove_projection).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveProjectionResult {
    /// Every stored version is removed, with its rows.
    Removed {
        /// How many versions were stored.
        versions: u64,
    },
    /// No version of the name is stored, or the name breaks the rule of [`Projection::NAME`].
    Absent,
    /// This node declares the projection; nothing is removed.
    Declared,
}

/// The most failing actors a status lists.
const STATUS_FAILING: usize = 10;

/// A projection as a node keeps it, without its types.
pub(crate) trait Declared: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn version(&self) -> u32;
    fn filters(&self) -> &'static [&'static str];
    fn sources(&self) -> Vec<String>;
    fn external_sources(&self) -> Vec<String>;
    fn takes(&self, contract: &Contract) -> bool;
    /// The JSON Schema of a row.
    fn schema(&self) -> Value;
    /// The rows of `actor` as the store takes them, or why there are none.
    fn rows(self: Arc<Self>, actor: SourceActor) -> BoxFuture<'static, Result<Vec<ProjectionRow>, String>>;
}

/// A [`Projection`] as a [`Declared`].
struct Declare<P>(P);

impl<P: Projection> Declared for Declare<P> {
    fn name(&self) -> &'static str {
        P::NAME
    }

    fn version(&self) -> u32 {
        P::VERSION
    }

    fn filters(&self) -> &'static [&'static str] {
        P::FILTERS
    }

    fn sources(&self) -> Vec<String> {
        self.0.sources().iter().map(|s| (*s).to_owned()).collect()
    }

    fn external_sources(&self) -> Vec<String> {
        self.0.external_sources().iter().map(|s| (*s).to_owned()).collect()
    }

    fn takes(&self, contract: &Contract) -> bool {
        self.0.takes(contract)
    }

    fn schema(&self) -> Value {
        crate::schema::root_schema::<P::Row>()
    }

    fn rows(self: Arc<Self>, actor: SourceActor) -> BoxFuture<'static, Result<Vec<ProjectionRow>, String>> {
        Box::pin(async move {
            let rows = self.0.rows(&actor).await.map_err(|e| e.to_string())?;
            store_rows(rows, P::FILTERS)
        })
    }
}

/// `projection` as a node keeps it.
pub(crate) fn declare<P: Projection>(projection: P) -> Arc<dyn Declared> {
    Arc::new(Declare(projection))
}

/// A projection this node declares, without its types, from [`ActorSystem::projection`]: what the HTTP API serves.
/// Its name, version, filters, sources and row's schema are this node's declaration; its rows are those of the version
/// reads serve, which another node may have built.
#[derive(Clone)]
pub struct DeclaredProjection {
    system: ActorSystem,
    store: Store,
    declared: Arc<dyn Declared>,
    hub: Arc<Hub>,
}

impl fmt::Debug for DeclaredProjection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeclaredProjection")
            .field("name", &self.name())
            .field("version", &self.version())
            .field("filters", &self.filters())
            .finish_non_exhaustive()
    }
}

impl DeclaredProjection {
    pub(crate) fn new(system: ActorSystem, store: Store, declared: Arc<dyn Declared>, hub: Arc<Hub>) -> Self {
        Self { system, store, declared, hub }
    }

    /// Its [`Projection::NAME`].
    pub fn name(&self) -> &'static str {
        self.declared.name()
    }

    /// The [`Projection::VERSION`] this node declares.
    pub fn version(&self) -> u32 {
        self.declared.version()
    }

    /// Its [`Projection::FILTERS`].
    pub fn filters(&self) -> &'static [&'static str] {
        self.declared.filters()
    }

    /// Its [`Projection::sources`]: the types it names. [`Self::status`] also gives those it takes.
    pub fn sources(&self) -> Vec<String> {
        self.declared.sources()
    }

    /// The JSON Schema (draft 2020-12) of this node's [`Projection::Row`], as a standalone document.
    pub fn schema(&self) -> Value {
        self.declared.schema()
    }

    /// A read of its rows, each as its JSON: [`ActorSystem::rows`] without the projection's type.
    pub fn rows(&self) -> RowsQuery<Value> {
        let declared = &self.declared;
        RowsQuery::of(self.store.clone(), declared.name(), declared.version(), declared.filters())
    }

    /// Hints of when to read its rows again (`GET /projections/{name}/changes`), sent by this node's own runner: first
    /// [`ProjectionChange::Resync`]; [`ProjectionChange::Changed`] after the rows of a source in the version reads
    /// serve changed (a commit that leaves an actor's rows as they were sends none, but now and then one too many, such
    /// as the first after the node's start), which also a deleted source sends, whatever version this node builds and
    /// also when its type is no source any more; and
    /// `Resync` when a scan finds that the version reads serve or its completeness changed (this node's own completion
    /// at once, another node's or an operator's removal at the start of this node's next scan), after the scan that
    /// follows a store error or a [`Resync`](crate::ActorChange::Resync) of the actor feed, and to a reader that lags.
    /// While this node builds a version beside a complete older one, its writes send nothing, as reads do not return
    /// them. No history or replay: one commit can send several hints, so read again after a short pause.
    ///
    /// The stream ends when the runner stops because a newer version completed (after a last `Resync`), and when the
    /// node stops. While no runner runs (the node not started, stopping or stopped, or its runner stopped) it ends at
    /// once without an item. Under `TestActors` the scans of `run_until_idle` send the hints as the runner does, and a
    /// stream lasts until the node stops; as they have no change feed and a scan finds no deleted actor, a deleted
    /// source sends no `Changed` there.
    pub fn changes(&self) -> ProjectionChanges {
        self.hub.subscribe()
    }

    /// Its status on this node, as [`ActorSystem::projections`] gives it.
    pub async fn status(&self) -> Result<ProjectionStatus, OpError> {
        self.system.projection_status(self.name()).await
    }
}

/// `rows` as the store takes them: each row's JSON, with the declared `filters` taken from its top-level fields.
fn store_rows<R: Serialize>(rows: Rows<R>, filters: &[&str]) -> Result<Vec<ProjectionRow>, String> {
    rows.items
        .into_iter()
        .map(|(key, ord, row)| {
            let row = serde_json::to_value(&row).map_err(|e| format!("row '{key}' cannot be encoded: {e}"))?;
            let mut fields = Map::new();
            for &name in filters {
                match row.get(name) {
                    None | Some(Value::Null) => {}
                    Some(Value::String(value)) => {
                        fields.insert(name.to_owned(), Value::String(value.clone()));
                    }
                    Some(_) => return Err(format!("row '{key}': the filter field '{name}' is not a string")),
                }
            }
            Ok(ProjectionRow { key, ord, filters: fields, row })
        })
        .collect()
}

/// Checks `name` by the rule of [`Projection::NAME`], for a tool that takes a projection's name, such as the command
/// line: the error says the rule.
pub fn check_name(name: &str) -> Result<(), String> {
    stored::check_name(name).map_err(|e| e.to_string())
}

/// Why the declared projections cannot run: one sentence per fault, each naming its projection. The sources are not
/// checked against the hosted types, as a node may host none of them.
pub(crate) fn problems(declared: &[Arc<dyn Declared>]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut names = HashSet::new();
    for projection in declared {
        let name = projection.name();
        let mut problem = |text: String| problems.push(format!("Projection {name}: {text}"));
        if let Err(e) = stored::check_name(name) {
            problem(e.to_string());
        }
        if !names.insert(name) {
            problem("declared twice".to_owned());
        }
        if projection.version() == 0 {
            problem("VERSION starts at 1".to_owned());
        }
        let filters = projection.filters();
        if filters.len() > stored::MAX_FILTERS {
            problem(format!("at most {} FILTERS, got {}", stored::MAX_FILTERS, filters.len()));
        }
        for filter in filters {
            if let Err(e) = stored::check_filter(filter, "") {
                problem(e);
            }
        }
        let sources = projection.sources();
        for source in &sources {
            if let Err(e) = TypeName::parse(source) {
                problem(format!("source '{}' is no type name: {e}", source.escape_debug()));
            }
        }
        for source in projection.external_sources().iter().filter(|source| !sources.contains(source)) {
            problem(format!("external source '{}' is not one of its sources", source.escape_debug()));
        }
    }
    problems
}

/// One line for each external source of `declared` whose type is not `known`: a mistyped one gives an empty list and
/// no error.
pub(crate) fn unknown_sources(declared: &[Arc<dyn Declared>], known: impl Fn(&str) -> bool) -> Vec<String> {
    let mut lines = Vec::new();
    for projection in declared {
        for source in projection.external_sources().iter().filter(|source| !known(source)) {
            lines.push(format!(
                "Projection {}: no type {source} is registered yet; its rows come once a worker registers it",
                projection.name()
            ));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Serialize, serde::Deserialize, JsonSchema)]
    struct Row {
        state: Option<String>,
        n: i64,
    }

    #[test]
    fn filters_are_the_rows_top_level_strings_and_a_missing_or_null_one_is_none() {
        let rows =
            Rows::new().row("a", 2, Row { state: Some("open".into()), n: 1 }).row("b", 1, Row { state: None, n: 2 });
        let stored = store_rows(rows, &["state", "absent"]).unwrap();
        assert_eq!(stored[0].filters, json!({"state": "open"}).as_object().unwrap().clone());
        assert!(stored[1].filters.is_empty());
        assert_eq!((stored[0].key.as_str(), stored[0].ord, stored[1].ord), ("a", 2, 1));
        let error = store_rows(Rows::new().row("c", 0, Row { state: None, n: 3 }), &["n"]).unwrap_err();
        assert!(error.contains("row 'c': the filter field 'n' is not a string"), "{error}");
    }
}
