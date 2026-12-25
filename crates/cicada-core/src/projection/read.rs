//! The read of a projection's rows: [`RowsQuery`].

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::Projection;
use crate::address::ActorAddress;
use crate::store::projection::ReadRows;
use crate::store::{Backend, PageCursor, Store, StoreError};

/// The most rows of one page.
const MAX_LIMIT: usize = 1_000;
/// The rows of a page when the query sets no limit.
const DEFAULT_LIMIT: usize = 100;
/// How often a read picks the version again when a completion removed the one it picked.
const PICKS: usize = 3;

/// A row as a read gives it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ProjectedRow<R> {
    /// The actor it was made from.
    pub source: ActorAddress,
    /// Its key, unique within that actor.
    pub key: String,
    /// Its place in the order.
    pub ord: i64,
    /// The row.
    pub row: R,
}

/// One page of a read.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RowsPage<R> {
    /// The version read: the highest complete one, or the declared one while none is complete.
    pub version: u32,
    /// Whether that version is complete; `false` while its rows are still being built, and before any is written.
    pub complete: bool,
    /// The rows, by `(ord, source, key)`, or the reverse with [`RowsQuery::descending`].
    pub items: Vec<ProjectedRow<R>>,
    /// The cursor of the next page, for [`RowsQuery::after`]; `None` on the last page.
    pub next: Option<PageCursor>,
}

/// Why a read failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RowsError {
    /// The query is invalid (a filter that is not declared or is given twice, a limit outside 1 to 1,000, a cursor
    /// that does not decode), or a row does not decode as the projection's row.
    #[error("{0}")]
    Invalid(String),
    /// The cursor is of another version than the one read now: read again from the first page.
    #[error("the cursor is of version {cursor}, and version {current} is read now: read again from the first page")]
    VersionChanged {
        /// The version of the cursor.
        cursor: u32,
        /// The version read now.
        current: u32,
    },
    /// The store failed.
    #[error(transparent)]
    Store(StoreError),
}

impl From<StoreError> for RowsError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Invalid(text) => RowsError::Invalid(text),
            other => RowsError::Store(other),
        }
    }
}

/// A read of the rows of `P`, from [`ActorSystem::rows`](crate::ActorSystem::rows): the highest complete version,
/// any node's, or `P::VERSION` as far as it is built while none is complete. Set the filters and the page, then call
/// [`Self::page`]. A [`RowsQuery<Value>`] is the same read of a projection this node declares, from
/// [`DeclaredProjection::rows`](super::DeclaredProjection::rows), with each row as its JSON.
///
/// ```no_run
/// # use cicada::projection::{Projection, Rows, SourceActor};
/// # #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
/// # struct FindingRow { repo: String }
/// # struct CodeFindings;
/// # impl Projection for CodeFindings {
/// #     const NAME: &'static str = "code-findings";
/// #     const VERSION: u32 = 1;
/// #     const FILTERS: &'static [&'static str] = &["repo"];
/// #     type Row = FindingRow;
/// #     fn sources(&self) -> &[&str] { &["sigrid.repo"] }
/// #     async fn rows(&self, _: &SourceActor) -> Result<Rows<FindingRow>, cicada::HandlerError> { Ok(Rows::new()) }
/// # }
/// # async fn example(system: cicada::ActorSystem) -> Result<(), cicada::projection::RowsError> {
/// let page = system.rows::<CodeFindings>().filter("repo", "monorepo").limit(50).page().await?;
/// if let Some(next) = page.next {
///     let more = system.rows::<CodeFindings>().filter("repo", "monorepo").limit(50).after(next).page().await?;
/// }
/// # Ok(()) }
/// ```
pub struct RowsQuery<P> {
    store: Store,
    name: &'static str,
    /// The version read while none is complete.
    version: u32,
    /// The filters the projection declares.
    declared: &'static [&'static str],
    filters: BTreeMap<String, String>,
    problem: Option<String>,
    descending: bool,
    after: Option<PageCursor>,
    limit: usize,
    projection: PhantomData<fn() -> P>,
}

impl<P> fmt::Debug for RowsQuery<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RowsQuery")
            .field("projection", &self.name)
            .field("filters", &self.filters)
            .field("descending", &self.descending)
            .field("after", &self.after)
            .field("limit", &self.limit)
            .finish()
    }
}

impl<P: Projection> RowsQuery<P> {
    pub(crate) fn new(store: Store) -> Self {
        Self::of(store, P::NAME, P::VERSION, P::FILTERS)
    }

    /// Reads the page. A completion between two pages makes a cursor of the older version fail with
    /// [`RowsError::VersionChanged`]; a completion during the read makes it pick the version again, at most 3 times,
    /// then fail with [`RowsError::Store`].
    pub async fn page(&self) -> Result<RowsPage<P::Row>, RowsError> {
        self.read().await
    }
}

impl RowsQuery<Value> {
    /// Reads the page as a typed read does, with each row as its JSON.
    pub async fn page(&self) -> Result<RowsPage<Value>, RowsError> {
        self.read().await
    }
}

impl<P> RowsQuery<P> {
    /// A read of the projection `name`, whose version on this node is `version` and whose filters are `declared`.
    pub(crate) fn of(store: Store, name: &'static str, version: u32, declared: &'static [&'static str]) -> Self {
        Self {
            store,
            name,
            version,
            declared,
            filters: BTreeMap::new(),
            problem: None,
            descending: false,
            after: None,
            limit: DEFAULT_LIMIT,
            projection: PhantomData,
        }
    }

    /// Only the rows whose field `name`, one of [`Projection::FILTERS`], is `value`. Another name, or one given
    /// twice, fails the read with [`RowsError::Invalid`], which names the declared filters.
    pub fn filter(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name = name.into();
        if !self.declared.contains(&name.as_str()) {
            let declared = match self.declared {
                [] => "it declares none".to_owned(),
                filters => format!("its filters are {}", filters.join(", ")),
            };
            let name = name.escape_debug();
            self.problem.get_or_insert(format!("{} declares no filter '{name}': {declared}", self.name));
        } else if self.filters.insert(name.clone(), value.into()).is_some() {
            self.problem.get_or_insert(format!("the filter '{name}' is given twice"));
        }
        self
    }

    /// The rows in the reverse order: by `(ord, source, key)` from the highest.
    pub fn descending(mut self) -> Self {
        self.descending = true;
        self
    }

    /// The rows after `cursor`, the [`RowsPage::next`] of the page before, read with the same filters and order.
    pub fn after(mut self, cursor: PageCursor) -> Self {
        self.after = Some(cursor);
        self
    }

    /// At most `limit` rows, 1 to 1,000; 100 when not set.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    /// The page, with each row decoded as `R`.
    async fn read<R: DeserializeOwned>(&self) -> Result<RowsPage<R>, RowsError> {
        if let Some(problem) = &self.problem {
            return Err(RowsError::Invalid(problem.clone()));
        }
        if !(1..=MAX_LIMIT).contains(&self.limit) {
            return Err(RowsError::Invalid(format!("A limit is 1 to {MAX_LIMIT}, got {}", self.limit)));
        }
        let after = self.after.as_ref().map(decode_cursor).transpose()?;
        for _ in 0..PICKS {
            let versions = self.store.projection_versions(self.name).await?;
            let (version, complete) = match versions.iter().filter(|v| v.complete).map(|v| v.version).max() {
                Some(version) => (version, true),
                None => (self.version, false),
            };
            if let Some((cursor, _)) = &after
                && *cursor != version
            {
                return Err(RowsError::VersionChanged { cursor: *cursor, current: version });
            }
            if !versions.iter().any(|v| v.version == version) {
                // Nothing of it is written yet.
                return Ok(RowsPage { version, complete, items: Vec::new(), next: None });
            }
            let inner = after.as_ref().map(|(_, inner)| inner);
            let page = match self
                .store
                .read_rows(self.name, version, &self.filters, self.descending, inner, self.limit)
                .await?
            {
                ReadRows::Rows(page) => page,
                ReadRows::Superseded => continue,
            };
            let items = page
                .items
                .into_iter()
                .map(|stored| {
                    let row = serde_json::from_value(stored.row).map_err(|e| {
                        RowsError::Invalid(format!(
                            "Row '{}' of {} of version {version} does not decode: {e}",
                            stored.key, stored.source
                        ))
                    })?;
                    Ok(ProjectedRow { source: stored.source, key: stored.key, ord: stored.ord, row })
                })
                .collect::<Result<_, RowsError>>()?;
            let next = page.next.map(|inner| encode_cursor(version, &inner));
            return Ok(RowsPage { version, complete, items, next });
        }
        Err(RowsError::Store(StoreError::unavailable(format!(
            "the versions of projection {} changed during {PICKS} reads in a row",
            self.name
        ))))
    }
}

/// A cursor of `version`: the JSON array `[version, inner]`.
fn encode_cursor(version: u32, inner: &PageCursor) -> PageCursor {
    PageCursor(serde_json::json!([version, inner.0]).to_string())
}

/// The version and the store's cursor of an [`encode_cursor`].
fn decode_cursor(cursor: &PageCursor) -> Result<(u32, PageCursor), RowsError> {
    serde_json::from_str::<(u32, String)>(&cursor.0)
        .map(|(version, inner)| (version, PageCursor(inner)))
        .map_err(|_| RowsError::Invalid(format!("Invalid cursor '{cursor}'")))
}
