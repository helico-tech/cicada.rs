//! The reads of a projection's rows: [`RowsQuery`], a page or a count.

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use std::ops::{Bound, RangeBounds};

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::Projection;
use crate::address::ActorAddress;
use crate::store::projection::{CountRows, ReadRows, RowsFilter, check_rows_filter, check_version, cursor_at};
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

impl<R> RowsPage<R> {
    /// The cursor of the rows after `row`, one of this page: for a reader that stops inside a page, as it takes only
    /// some of its rows. Read on with the same filters and order.
    pub fn cursor_after(&self, row: &ProjectedRow<R>) -> PageCursor {
        encode_cursor(self.version, &cursor_at(row.ord, &row.source, &row.key))
    }
}

/// The answer of [`RowsQuery::count_by`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RowCounts {
    /// The version read, as in [`RowsPage::version`].
    pub version: u32,
    /// Whether that version is complete, as in [`RowsPage::complete`].
    pub complete: bool,
    /// One group for each set of values that the rows have in the fields, ordered by those values; none without rows.
    pub groups: Vec<RowCount>,
}

/// A group of [`RowCounts`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RowCount {
    /// The value of each field the count is by; a field that these rows do not have is not in it.
    pub values: BTreeMap<String, String>,
    /// How many rows, at least 1.
    pub count: u64,
}

/// Why a read failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RowsError {
    /// The query is invalid (a filter that is not declared, is given twice or has no value, a label beyond its bounds,
    /// a limit outside 1 to 1,000, a cursor that does not decode, a count of more than 1,000 groups), or a row does not
    /// decode as the projection's row.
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
    /// The version that [`RowsQuery::version`] asks for is removed, because a higher one is complete.
    #[error("version {version} is removed: version {current} is complete")]
    VersionRemoved {
        /// The version asked for.
        version: u32,
        /// The complete one.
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

/// A read of the rows of `P`, from [`ActorSystem::rows`](crate::ActorSystem::rows): the highest complete version, any
/// node's, or `P::VERSION` as far as it is built while none is complete. Set the conditions, all of which a row must
/// pass, and the page, then call [`Self::page`], or [`Self::count_by`] for the number of rows. A [`RowsQuery<Value>`]
/// is the same read of a projection this node declares, from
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
/// for group in system.rows::<CodeFindings>().label("team", "core").count_by(&["repo"]).await?.groups {
///     println!("{:?}: {}", group.values.get("repo"), group.count);
/// }
/// # Ok(()) }
/// ```
pub struct RowsQuery<P> {
    store: Store,
    name: &'static str,
    /// The version read while none is complete.
    version: u32,
    /// The version to read, complete or not.
    only: Option<u32>,
    /// The filters the projection declares.
    declared: &'static [&'static str],
    filter: RowsFilter,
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
            .field("version", &self.only)
            .field("filter", &self.filter)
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
            only: None,
            declared,
            filter: RowsFilter::default(),
            problem: None,
            descending: false,
            after: None,
            limit: DEFAULT_LIMIT,
            projection: PhantomData,
        }
    }

    /// Only the rows whose field `name`, one of [`Projection::FILTERS`], is `value`. Another name, or one given
    /// twice, fails the read with [`RowsError::Invalid`], which names the declared filters.
    pub fn filter(self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.filter_any(name, [value])
    }

    /// Only the rows whose field `name` is one of `values`, 1 to 100: [`Self::filter`] with more than one value.
    pub fn filter_any<V: Into<String>>(mut self, name: impl Into<String>, values: impl IntoIterator<Item = V>) -> Self {
        let name = name.into();
        if let Err(problem) = self.declares(&name) {
            self.problem.get_or_insert(problem);
            return self;
        }
        let values = values.into_iter().map(Into::into).collect();
        if self.filter.fields.insert(name.clone(), values).is_some() {
            self.problem.get_or_insert(format!("the filter '{name}' is given twice"));
        }
        self
    }

    /// Only the rows of the actors whose address starts with `prefix`, a plain string prefix as that of
    /// [`ActorFilter`](crate::ActorFilter): `ci.build/` for one type, `ci.build/main-` for some of its keys. A second
    /// call replaces it.
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.filter.prefix = prefix.into();
        self
    }

    /// Only the rows of the actors that have the label `name` with `value`. Repeat it for more labels, all of which an
    /// actor must have; a name given twice keeps the last value.
    pub fn label(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.filter.labels.insert(name.into(), value.into());
        self
    }

    /// Only the rows of the children of `parent`, not of their children.
    pub fn parent(mut self, parent: &ActorAddress) -> Self {
        self.filter.parent = Some(parent.clone());
        self
    }

    /// Only the rows whose place in the order is in `range`, such as `since..` or `since..until`. A second call
    /// replaces it.
    pub fn ord(mut self, range: impl RangeBounds<i64>) -> Self {
        // Beyond the last or the first number there is no row: the lowest order is then above the highest.
        let (min, max) = match (range.start_bound(), range.end_bound()) {
            (Bound::Excluded(&i64::MAX), _) | (_, Bound::Excluded(&i64::MIN)) => (Some(i64::MAX), Some(i64::MIN)),
            (start, end) => (
                match start {
                    Bound::Included(min) => Some(*min),
                    Bound::Excluded(min) => Some(min + 1),
                    Bound::Unbounded => None,
                },
                match end {
                    Bound::Included(max) => Some(*max),
                    Bound::Excluded(max) => Some(max - 1),
                    Bound::Unbounded => None,
                },
            ),
        };
        (self.filter.min_ord, self.filter.max_ord) = (min, max);
        self
    }

    /// Reads `version` and no other, complete or not: [`RowsPage::complete`] says which. Before its first row is
    /// written the read is empty; once a higher version is complete it fails with [`RowsError::VersionRemoved`]. For a
    /// reader that cannot use the rows of an older version while the new one is built.
    pub fn version(mut self, version: u32) -> Self {
        self.only = Some(version);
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

    /// Counts the rows that pass the conditions, for each set of values they have in the fields `by`, each one of
    /// [`Projection::FILTERS`]; one group for all of them when `by` is empty. The page (its cursor, limit and order)
    /// does not matter. It reads every row it counts. More than 1,000 groups are [`RowsError::Invalid`].
    pub async fn count_by(&self, by: &[&str]) -> Result<RowCounts, RowsError> {
        self.check()?;
        for (i, field) in by.iter().enumerate() {
            self.declares(field).map_err(RowsError::Invalid)?;
            if by[..i].contains(field) {
                return Err(RowsError::Invalid(format!("the count is by '{field}' twice")));
            }
        }
        for _ in 0..PICKS {
            let (version, complete, stored) = self.pick(None).await?;
            if !stored {
                return Ok(RowCounts { version, complete, groups: Vec::new() });
            }
            let groups = match self.store.count_rows(self.name, version, &self.filter, by).await? {
                CountRows::Groups(groups) => groups,
                CountRows::Superseded => continue,
            };
            let named = |values: Vec<Option<String>>| {
                by.iter().zip(values).filter_map(|(field, value)| Some(((*field).to_owned(), value?))).collect()
            };
            let groups = groups.into_iter().map(|g| RowCount { values: named(g.values), count: g.count }).collect();
            return Ok(RowCounts { version, complete, groups });
        }
        Err(self.versions_changed())
    }

    /// Why `name` is no filter of the projection, when it is none.
    fn declares(&self, name: &str) -> Result<(), String> {
        if self.declared.contains(&name) {
            return Ok(());
        }
        let declared = match self.declared {
            [] => "it declares none".to_owned(),
            filters => format!("its filters are {}", filters.join(", ")),
        };
        Err(format!("{} declares no filter '{}': {declared}", self.name, name.escape_debug()))
    }

    /// Fails for a condition that is invalid, also when there is nothing to read yet.
    fn check(&self) -> Result<(), RowsError> {
        if let Some(problem) = &self.problem {
            return Err(RowsError::Invalid(problem.clone()));
        }
        check_rows_filter(&self.filter)?;
        Ok(check_version(self.only.unwrap_or(self.version))?)
    }

    /// The version to read now, whether it is complete and whether any of it is stored; `cursor` is the version of the
    /// cursor to go on from.
    async fn pick(&self, cursor: Option<u32>) -> Result<(u32, bool, bool), RowsError> {
        let versions = self.store.projection_versions(self.name).await?;
        let served = versions.iter().filter(|v| v.complete).map(|v| v.version).max();
        let version = self.only.or(served).unwrap_or(self.version);
        if let Some(cursor) = cursor
            && cursor != version
        {
            return Err(RowsError::VersionChanged { cursor, current: version });
        }
        let stored = versions.iter().find(|v| v.version == version);
        if stored.is_none()
            && let Some(current) = served
            && current > version
        {
            return Err(RowsError::VersionRemoved { version, current });
        }
        Ok((version, stored.is_some_and(|v| v.complete), stored.is_some()))
    }

    fn versions_changed(&self) -> RowsError {
        RowsError::Store(StoreError::unavailable(format!(
            "the versions of projection {} changed during {PICKS} reads in a row",
            self.name
        )))
    }

    /// The page, with each row decoded as `R`.
    async fn read<R: DeserializeOwned>(&self) -> Result<RowsPage<R>, RowsError> {
        self.check()?;
        if !(1..=MAX_LIMIT).contains(&self.limit) {
            return Err(RowsError::Invalid(format!("A limit is 1 to {MAX_LIMIT}, got {}", self.limit)));
        }
        let after = self.after.as_ref().map(decode_cursor).transpose()?;
        for _ in 0..PICKS {
            let (version, complete, stored) = self.pick(after.as_ref().map(|(version, _)| *version)).await?;
            if !stored {
                // Nothing of it is written yet.
                return Ok(RowsPage { version, complete, items: Vec::new(), next: None });
            }
            let inner = after.as_ref().map(|(_, inner)| inner);
            let page =
                match self.store.read_rows(self.name, version, &self.filter, self.descending, inner, self.limit).await?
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
        Err(self.versions_changed())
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
