//! The store side of projections (ADR 0102): the rows an app shapes from its actors, per projection name and version,
//! with what each version has handled of each source actor. The private [`Backend`](super::Backend) operations take
//! and return these types; [`check_rows`] and its siblings are the bounds that [`Store`](super::Store) checks before
//! any backend.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Map, Value};

use super::{PageCursor, StoreError, StoreResult};
use crate::address::ActorAddress;
use crate::contract::canonical_json;
use crate::runtime::limits;
use crate::time::Timestamp;

/// Longest projection name, in characters.
pub(crate) const MAX_NAME_LENGTH: usize = 128;
/// Longest key of a row, in bytes.
pub(crate) const MAX_KEY_BYTES: usize = 256;
/// Most rows of one source actor in one projection version.
pub(crate) const MAX_ROWS: usize = 10_000;
/// Most bytes of the rows of one source actor, their canonical JSON counted.
pub(crate) const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;
/// Most bytes of one row's canonical JSON.
pub(crate) const MAX_ROW_BYTES: usize = 64 * 1024;
/// Most filter fields of one row, and of one read.
pub(crate) const MAX_FILTERS: usize = 8;
/// Longest filter field name, in characters.
pub(crate) const MAX_FILTER_NAME_LENGTH: usize = 64;
/// Longest filter value, in bytes.
pub(crate) const MAX_FILTER_VALUE_BYTES: usize = 256;
/// Most values that a read takes for one filter field.
pub(crate) const MAX_FILTER_VALUES: usize = 100;
/// Most groups of one count.
pub(crate) const MAX_GROUPS: usize = 1_000;

/// One row an app made from a source actor: its key, unique for that actor, its order and its filter fields, each a
/// string.
#[derive(Debug, Clone, PartialEq, Hash)]
pub(crate) struct ProjectionRow {
    /// Names the row within its source actor.
    pub key: String,
    /// The row's place in a read, before its source and key.
    pub ord: i64,
    /// The fields a read may filter on; every value must be a string.
    pub filters: Map<String, Value>,
    /// The row itself.
    pub row: Value,
}

/// A stored row, as a read returns it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StoredRow {
    /// The actor it was made from.
    pub source: ActorAddress,
    /// Its key within that actor.
    pub key: String,
    /// Its order.
    pub ord: i64,
    /// The row itself.
    pub row: Value,
}

/// One life of an actor, as a projection result names it: compared for equality, never shown. The store gives each life
/// a number no other life of its database gets, at the create and at a restart in one commit; no claim or commit of the
/// actor changes it. The creation time counts too: a node from before the numbers that still runs restarts an actor of
/// PostgreSQL in place without a new one, and creates an actor of SQLite with the number 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Life {
    /// The number: 1 or more, or 0 for an actor made before schema version 18. On PostgreSQL it comes from the sequence
    /// of the epochs, `epoch_seq`, so the first one of a database with claims is higher.
    pub id: i64,
    /// The creation time.
    pub created_at: Timestamp,
}

/// The answer of a replace of an actor's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplaceResult {
    /// The actor's rows are the given ones.
    Replaced,
    /// The actor's rows were the given ones already, so only the snapshot they are of was written.
    Unchanged {
        /// The version of the last snapshot written before, of the same life; `version_of_source` when another write
        /// of that snapshot came first.
        before: i64,
    },
    /// The rows were made from another life of the actor, from a version it does not have, or from a snapshot older
    /// than the last one written.
    Stale,
    /// The actor does not exist.
    Gone,
    /// A higher version of the projection is complete.
    Superseded,
}

/// The answer of marking a projection version complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompleteResult {
    /// The version is complete, and every lower one removed.
    Completed,
    /// A higher version is complete; nothing changed.
    Superseded,
}

/// The answer of a removal of every version of a projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoveResult {
    /// Every version is removed, with its rows and handled snapshots.
    Removed {
        /// How many versions were stored.
        versions: u64,
    },
    /// No version is stored.
    Absent,
}

/// A stored version of a projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProjectionVersion {
    /// The version.
    pub version: u32,
    /// Whether it was marked complete.
    pub complete: bool,
}

/// A projection that is stored, from
/// [`ActorSystem::undeclared_projections`](crate::ActorSystem::undeclared_projections).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoredProjection {
    /// Its name.
    pub name: String,
    /// Its stored versions, the lowest first.
    pub versions: Vec<StoredProjectionVersion>,
}

/// One stored version of a [`StoredProjection`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoredProjectionVersion {
    /// The version.
    pub version: u32,
    /// Whether it was built completely.
    pub complete: bool,
    /// Store time at which the version was first recorded.
    pub created_at: Timestamp,
}

impl StoredProjection {
    /// The projections of `versions`, which are in the order of name and version.
    pub(crate) fn group(versions: impl IntoIterator<Item = (String, StoredProjectionVersion)>) -> Vec<Self> {
        let mut projections: Vec<Self> = Vec::new();
        for (name, version) in versions {
            match projections.last_mut() {
                Some(last) if last.name == name => last.versions.push(version),
                _ => projections.push(Self { name, versions: vec![version] }),
            }
        }
        projections
    }
}

/// An actor a projection version is behind on: never handled, or handled in another life or at another version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Behind {
    /// The actor.
    pub address: ActorAddress,
    /// Its version now.
    pub version: i64,
}

/// The answer of a read of rows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ReadRows {
    /// A page of rows, by `(ord, source, key)`.
    Rows(super::Page<StoredRow>),
    /// The version is not stored (a completion removed it, or it never was).
    Superseded,
}

/// The rows a read or a count is of: those that pass every condition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RowsFilter {
    /// Filter fields, each with the values a row may have in it.
    pub fields: BTreeMap<String, BTreeSet<String>>,
    /// A plain string prefix of the source's address; empty for every source.
    pub prefix: String,
    /// The labels the source actor has, all of them.
    pub labels: BTreeMap<String, String>,
    /// The parent of the source actor.
    pub parent: Option<ActorAddress>,
    /// The lowest order.
    pub min_ord: Option<i64>,
    /// The highest order.
    pub max_ord: Option<i64>,
}

impl RowsFilter {
    /// True when a condition is on the source actor and not on the row.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub(crate) fn reads_actors(&self) -> bool {
        !self.labels.is_empty() || self.parent.is_some()
    }

    /// Whether `row`, made from the actor at `source` with these `labels` and this `parent`, passes.
    #[cfg(feature = "testing")]
    pub(crate) fn matches(
        &self,
        source: &str,
        row: &ProjectionRow,
        labels: &BTreeMap<String, String>,
        parent: Option<&ActorAddress>,
    ) -> bool {
        let value = |name: &str| row.filters.get(name).and_then(Value::as_str);
        self.fields.iter().all(|(name, values)| value(name).is_some_and(|value| values.contains(value)))
            && source.starts_with(&self.prefix)
            && self.labels.iter().all(|(name, value)| labels.get(name) == Some(value))
            && self.parent.as_ref().is_none_or(|wanted| parent == Some(wanted))
            && self.min_ord.is_none_or(|min| row.ord >= min)
            && self.max_ord.is_none_or(|max| row.ord <= max)
    }
}

/// The rows of a count that have the same values in the fields it counts by.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Group {
    /// The value of each field, in the order asked; `None` for the rows without the field.
    pub values: Vec<Option<String>>,
    /// How many rows; at least 1.
    pub count: u64,
}

/// The answer of a count of rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CountRows {
    /// The groups, by their values.
    Groups(Vec<Group>),
    /// The version is not stored (a completion removed it, or it never was).
    Superseded,
}

/// `groups` as a count answers them: by their values, and at most [`MAX_GROUPS`], of which a store reads one more.
pub(crate) fn count_of(mut groups: Vec<Group>) -> StoreResult<CountRows> {
    if groups.len() > MAX_GROUPS {
        return Err(StoreError::Invalid(format!("The count has more than {MAX_GROUPS} groups: count by fewer fields")));
    }
    groups.sort();
    Ok(CountRows::Groups(groups))
}

/// Checks a projection name by the rule of a type name: 1 to 128 characters, `[a-z][a-z0-9._-]*`, so neither `.`,
/// `..` nor a leading `-` that a URL or a command line would misread.
pub(crate) fn check_name(name: &str) -> StoreResult<()> {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_');
    let first = name.chars().next().is_some_and(|c| c.is_ascii_lowercase());
    if !first || name.len() > MAX_NAME_LENGTH || !name.chars().all(allowed) {
        return Err(StoreError::Invalid(format!(
            "A projection name is 1 to {MAX_NAME_LENGTH} characters of a-z, 0-9, '.', '-' and '_' that start with a \
             letter, got '{}'",
            name.escape_debug()
        )));
    }
    Ok(())
}

/// Checks a projection version: from 1.
pub(crate) fn check_version(version: u32) -> StoreResult<()> {
    if version == 0 {
        return Err(StoreError::Invalid("A projection version starts at 1".into()));
    }
    Ok(())
}

/// Checks the rows of one source actor: at most 10,000 with unique keys of 1 to 256 bytes without NUL, each of at most
/// 64 KiB of canonical JSON nested at most [`MAX_DEPTH`](limits::MAX_DEPTH) without NUL, and at most 16 MiB together,
/// their keys and filter fields counted; at most 8 filter fields per row, each a [`check_filter`] field with a string
/// value.
pub(crate) fn check_rows(rows: &[ProjectionRow]) -> StoreResult<()> {
    let invalid = |text: String| Err(StoreError::Invalid(text));
    if rows.len() > MAX_ROWS {
        return invalid(format!("At most {MAX_ROWS} rows per actor are allowed, got {}", rows.len()));
    }
    let mut keys = HashSet::with_capacity(rows.len());
    let mut total = 0usize;
    for row in rows {
        let key = &row.key;
        if key.is_empty() || key.len() > MAX_KEY_BYTES || key.contains('\0') {
            return invalid(format!(
                "A row key is 1 to {MAX_KEY_BYTES} bytes without NUL, got '{}'",
                key.escape_debug()
            ));
        }
        if !keys.insert(key.as_str()) {
            return invalid(format!("Two rows of one actor have the key '{key}'"));
        }
        if row.filters.len() > MAX_FILTERS {
            return invalid(format!("Row '{key}': at most {MAX_FILTERS} filter fields, got {}", row.filters.len()));
        }
        for (name, value) in &row.filters {
            let Value::String(value) = value else {
                return invalid(format!("Row '{key}': the filter field '{name}' is not a string"));
            };
            check_filter(name, value).map_err(|e| StoreError::Invalid(format!("Row '{key}': {e}")))?;
        }
        limits::check_json(&format!("row '{key}'"), Some(&row.row)).map_err(StoreError::Invalid)?;
        let bytes = canonical_json(&row.row).len();
        if bytes > MAX_ROW_BYTES {
            return invalid(format!("Row '{key}' is {bytes} bytes of JSON, more than {MAX_ROW_BYTES}"));
        }
        total += bytes + key.len() + canonical_json(&Value::Object(row.filters.clone())).len();
        if total > MAX_SOURCE_BYTES {
            return invalid(format!("The rows of one actor are more than {MAX_SOURCE_BYTES} bytes"));
        }
    }
    Ok(())
}

/// Checks the conditions of a read: at most 8 fields, each a [`check_filter`] field with 1 to [`MAX_FILTER_VALUES`]
/// values; labels within their bounds; a prefix without NUL.
pub(crate) fn check_rows_filter(filter: &RowsFilter) -> StoreResult<()> {
    let invalid = |text: String| Err(StoreError::Invalid(text));
    if filter.fields.len() > MAX_FILTERS {
        return invalid(format!("At most {MAX_FILTERS} filter fields, got {}", filter.fields.len()));
    }
    for (name, values) in &filter.fields {
        if !(1..=MAX_FILTER_VALUES).contains(&values.len()) {
            return invalid(format!(
                "The filter field '{}' takes 1 to {MAX_FILTER_VALUES} values, got {}",
                name.escape_debug(),
                values.len()
            ));
        }
        for value in values {
            check_filter(name, value).map_err(StoreError::Invalid)?;
        }
    }
    if filter.prefix.contains('\0') {
        return invalid("A prefix of an address has no NUL".to_owned());
    }
    limits::check_labels(&filter.labels).map_err(|e| StoreError::Invalid(format!("Invalid label filter: {e}")))
}

/// Checks the fields of a count: at most 8 names of filter fields.
pub(crate) fn check_count_fields(by: &[&str]) -> StoreResult<()> {
    if by.len() > MAX_FILTERS {
        return Err(StoreError::Invalid(format!(
            "A count is by at most {MAX_FILTERS} filter fields, got {}",
            by.len()
        )));
    }
    by.iter().try_for_each(|name| check_filter(name, "").map_err(StoreError::Invalid))
}

/// Checks one filter field: a name of 1 to 64 characters, `[a-zA-Z][a-zA-Z0-9_]*`, so `endedAt` is one (SQLite builds
/// a JSON path from it), and a value of at most 256 bytes without NUL.
pub(crate) fn check_filter(name: &str, value: &str) -> Result<(), String> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let first = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
    if !first || name.len() > MAX_FILTER_NAME_LENGTH || !name.chars().all(allowed) {
        return Err(format!(
            "A filter field name is 1 to {MAX_FILTER_NAME_LENGTH} characters of a-z, A-Z, 0-9 and '_' that start with \
             a letter, got '{}'",
            name.escape_debug()
        ));
    }
    if value.len() > MAX_FILTER_VALUE_BYTES || value.contains('\0') {
        return Err(format!("The filter field '{name}' is at most {MAX_FILTER_VALUE_BYTES} bytes without NUL"));
    }
    Ok(())
}

/// The filter fields of a row as one JSON object, as the stores keep them.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) fn filters_json(filters: &Map<String, Value>) -> Value {
    Value::Object(filters.clone())
}

/// The cursor after `row` in a read: the JSON array `[ord, source, key]`.
pub(crate) fn row_cursor(row: &StoredRow) -> PageCursor {
    cursor_at(row.ord, &row.source, &row.key)
}

/// The cursor of the rows after the one at `ord` with this `source` and `key`.
pub(crate) fn cursor_at(ord: i64, source: &ActorAddress, key: &str) -> PageCursor {
    PageCursor(serde_json::json!([ord, source.as_str(), key]).to_string())
}

/// Decodes a [`row_cursor`] into `(ord, source, key)`.
pub(crate) fn decode_row_cursor(cursor: &PageCursor) -> StoreResult<(i64, String, String)> {
    serde_json::from_str(&cursor.0).map_err(|_| StoreError::Invalid(format!("Invalid cursor '{cursor}'")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(key: &str) -> ProjectionRow {
        ProjectionRow { key: key.into(), ord: 0, filters: Map::new(), row: json!({}) }
    }

    fn refused(result: StoreResult<()>, part: &str) {
        match result {
            Err(StoreError::Invalid(text)) => assert!(text.contains(part), "{text}"),
            other => panic!("expected invalid with '{part}', got {other:?}"),
        }
    }

    #[test]
    fn a_name_is_1_to_128_characters_of_its_alphabet() {
        check_name("cves.by-repo_2").unwrap();
        check_name(&"a".repeat(128)).unwrap();
        check_name("a").unwrap();
        for bad in ["", "Upper", "a b", "a/b", "ä", ".", "..", "-x", "9a", "_a", &"a".repeat(129)] {
            refused(check_name(bad), "projection name");
        }
    }

    #[test]
    fn a_version_starts_at_1() {
        check_version(1).unwrap();
        refused(check_version(0), "starts at 1");
    }

    #[test]
    fn a_key_is_1_to_256_bytes_without_nul_and_unique() {
        check_rows(&[row("a"), row(&"k".repeat(256))]).unwrap();
        refused(check_rows(&[row("")]), "row key");
        refused(check_rows(&[row(&"k".repeat(257))]), "row key");
        refused(check_rows(&[row("a\0b")]), "row key");
        refused(check_rows(&[row("a"), row("b"), row("a")]), "the key 'a'");
    }

    #[test]
    fn at_most_10000_rows_and_16_mib_per_actor() {
        let rows: Vec<_> = (0..10_000).map(|i| row(&i.to_string())).collect();
        check_rows(&rows).unwrap();
        let rows: Vec<_> = (0..10_001).map(|i| row(&i.to_string())).collect();
        refused(check_rows(&rows), "At most 10000 rows");
        let big = json!("x".repeat(60 * 1024));
        let rows: Vec<_> = (0..300).map(|i| ProjectionRow { row: big.clone(), ..row(&i.to_string()) }).collect();
        refused(check_rows(&rows), "more than 16777216 bytes");
        // 10,000 rows of 800 bytes are 8 MB; with 8 filter fields of 256 bytes each they pass 16 MiB.
        let row_of = |i: usize, filters: Map<String, Value>| ProjectionRow {
            row: json!("x".repeat(800)),
            filters,
            ..row(&i.to_string())
        };
        let full: Map<String, Value> = (0..8).map(|f| (format!("f{f}"), json!("v".repeat(256)))).collect();
        check_rows(&(0..10_000).map(|i| row_of(i, Map::new())).collect::<Vec<_>>()).unwrap();
        refused(check_rows(&(0..10_000).map(|i| row_of(i, full.clone())).collect::<Vec<_>>()), "more than 16777216");
    }

    #[test]
    fn a_row_is_at_most_64_kib_not_too_deep_and_without_nul() {
        let fits = json!("x".repeat(64 * 1024 - 2));
        check_rows(&[ProjectionRow { row: fits, ..row("a") }]).unwrap();
        let big = json!("x".repeat(64 * 1024));
        refused(check_rows(&[ProjectionRow { row: big, ..row("a") }]), "more than 65536");
        let mut deep = json!(1);
        for _ in 0..=limits::MAX_DEPTH {
            deep = json!([deep]);
        }
        refused(check_rows(&[ProjectionRow { row: deep, ..row("a") }]), "row 'a'");
        refused(check_rows(&[ProjectionRow { row: json!({"t": "a\0"}), ..row("a") }]), "row 'a'");
    }

    #[test]
    fn filters_are_at_most_8_strings_with_bounded_names_and_values() {
        let filters = |pairs: &[(&str, Value)]| pairs.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
        let with = |f: Map<String, Value>| check_rows(&[ProjectionRow { filters: f, ..row("a") }]);
        with(filters(&[("state", json!("open")), ("repo_2", json!("x".repeat(256)))])).unwrap();
        with(filters(&[("endedAt", json!("2026")), ("X", json!("v"))])).unwrap();
        refused(with(filters(&[("_x", json!("open"))])), "filter field name");
        refused(with(filters(&[("9x", json!("open"))])), "filter field name");
        refused(with(filters(&[("", json!("open"))])), "filter field name");
        refused(with(filters(&[("state", json!(1))])), "not a string");
        refused(with(filters(&[("state", json!(null))])), "not a string");
        refused(with(filters(&[("a.b", json!("open"))])), "filter field name");
        refused(with(filters(&[(&"n".repeat(65), json!("open"))])), "filter field name");
        refused(with(filters(&[("state", json!("x".repeat(257)))])), "at most 256 bytes");
        refused(with(filters(&[("state", json!("a\0"))])), "without NUL");
        let nine: Map<String, Value> = (0..9).map(|i| (format!("f{i}"), json!("v"))).collect();
        refused(with(nine), "at most 8 filter fields");

        let read = |fields: usize, values: usize| RowsFilter {
            fields: (0..fields).map(|f| (format!("f{f}"), (0..values).map(|v| v.to_string()).collect())).collect(),
            ..Default::default()
        };
        check_rows_filter(&read(8, 100)).unwrap();
        refused(check_rows_filter(&read(9, 1)), "At most 8");
        refused(check_rows_filter(&read(1, 0)), "takes 1 to 100 values");
        refused(check_rows_filter(&read(1, 101)), "takes 1 to 100 values");
        let field = |name: &str| RowsFilter {
            fields: BTreeMap::from([(name.to_owned(), BTreeSet::from(["v".to_owned()]))]),
            ..Default::default()
        };
        check_rows_filter(&field("endedAt")).unwrap();
        refused(check_rows_filter(&field("_x")), "filter field name");
    }

    #[test]
    fn a_prefix_has_no_nul_and_the_labels_and_the_fields_of_a_count_have_their_bounds() {
        refused(check_rows_filter(&RowsFilter { prefix: "a\0".into(), ..Default::default() }), "no NUL");
        let labels = BTreeMap::from([("Repo".to_owned(), "x".to_owned())]);
        refused(check_rows_filter(&RowsFilter { labels, ..Default::default() }), "Invalid label filter");
        check_count_fields(&[]).unwrap();
        check_count_fields(&["a"; 8]).unwrap();
        refused(check_count_fields(&["a"; 9]), "at most 8");
        refused(check_count_fields(&["a.b"]), "filter field name");
    }

    #[test]
    fn a_count_has_at_most_1000_groups_in_the_order_of_their_values() {
        let group = |i: usize| Group { values: vec![Some(format!("{i:04}"))], count: 1 };
        let CountRows::Groups(groups) = count_of((0..1000).rev().map(group).collect()).unwrap() else {
            panic!("groups");
        };
        assert!(groups.is_sorted());
        refused(count_of((0..1001).map(group).collect()).map(|_| ()), "more than 1000 groups");
    }

    #[test]
    fn a_cursor_reads_back_and_a_bad_one_is_invalid() {
        let row =
            StoredRow { source: ActorAddress::parse("t/a").unwrap(), key: "k \"1\"".into(), ord: -5, row: json!({}) };
        let cursor = row_cursor(&row);
        assert_eq!(decode_row_cursor(&cursor).unwrap(), (-5, row.source.to_string(), row.key.clone()));
        refused(decode_row_cursor(&PageCursor("nope".into())).map(|_| ()), "Invalid cursor");
    }
}
