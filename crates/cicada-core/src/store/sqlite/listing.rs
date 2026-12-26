//! The statements of the listings of outcomes and of pending messages. A page of either is up to three selects: the
//! rows that an index gives in the order of the listing, the page of those that pass the filters without an index, and
//! the edge, the last of the rows that a page looks at (ADR 0130).

use sqlx::{AssertSqlSafe, QueryBuilder, Sqlite, SqliteConnection};

use super::rows::micros;
use super::store::{MESSAGE_COLUMNS, OUTCOME_COLUMNS, fetch_optional, prefix_len};
use crate::address::ActorAddress;
use crate::store::support::PendingAfter;
use crate::store::{MessageFilter, OutcomeStatus, OutcomesQuery, StoreResult};
use crate::time;

/// The most outcomes that a page of a listing reads through `outcomes_by_actor` only to sort them.
pub(super) const SORTED_OUTCOMES: i64 = 10_000;

/// Makes a prefix the end of the range of the addresses under it.
const UPPER: &str = " || char(0x10FFFF)";

/// The page of the outcomes that `query` asks for, from the place `after` on.
///
/// `by_actor` reads `outcomes_by_actor`: the actor at the address `prefix` in order, merged with those whose address
/// is longer (`order/71` for `order/7`), whose rows are all read and sorted; [`lists_by_actor`] decides it. A
/// correlation id is read through its own index and sorted. The open failures come from `outcomes_open`. Otherwise the
/// page goes by time, through `outcomes_finished`, or through `outcomes_failures` with a status, until it is full. The
/// newest first reads the same index from its other end.
pub(super) struct OutcomePage<'a> {
    pub(super) query: &'a OutcomesQuery,
    pub(super) by_actor: bool,
    /// The store time before which outcomes are past the retention, and now, in microseconds.
    pub(super) cutoff: i64,
    pub(super) now: i64,
    pub(super) after: Option<(i64, String)>,
}

impl OutcomePage<'_> {
    /// The page, with one row more than `limit`.
    pub(super) fn page(&self, limit: usize) -> QueryBuilder<Sqlite> {
        let mut q = QueryBuilder::new("");
        match self.query.bound() {
            None => self.rows(&mut q, OUTCOME_COLUMNS),
            Some(bound) => {
                q.push("SELECT ").push(OUTCOME_COLUMNS).push(" FROM (");
                self.rows(&mut q, OUTCOME_COLUMNS);
                q.push(" LIMIT ").push_bind(bound as i64).push(") WHERE true");
                self.unindexed(&mut q);
                q.push(self.order());
            }
        }
        q.push(" LIMIT ").push_bind(limit as i64 + 1);
        q
    }

    /// The last of the first `bound` rows that the page looks at, when there are as many.
    pub(super) fn edge(&self, bound: usize) -> QueryBuilder<Sqlite> {
        let mut q = QueryBuilder::new("");
        self.rows(&mut q, "finished_at, message_id");
        q.push(" LIMIT 1 OFFSET ").push_bind(bound as i64 - 1);
        q
    }

    fn order(&self) -> &'static str {
        if self.query.newest_first {
            " ORDER BY finished_at DESC, message_id DESC"
        } else {
            " ORDER BY finished_at, message_id"
        }
    }

    /// The `columns` of the rows that an index gives, in the order of the listing.
    fn rows(&self, q: &mut QueryBuilder<Sqlite>, columns: &str) {
        const BY_ACTOR: &str = "INDEXED BY outcomes_by_actor";
        let prefix = self.prefix();
        let one_actor = self.query.address.is_some();
        if self.query.correlation_id.is_some() || self.query.open_failures() {
            let index = match self.query.correlation_id {
                Some(_) => "INDEXED BY outcomes_correlation_id",
                None => "INDEXED BY outcomes_open",
            };
            self.select(q, columns, index);
            if one_actor {
                q.push(" AND actor_address = ").push_bind(prefix.to_owned());
            }
        } else if self.by_actor {
            self.select(q, columns, BY_ACTOR);
            q.push(" AND actor_address = ").push_bind(prefix.to_owned());
            if !one_actor {
                q.push(" UNION ALL ");
                self.select(q, columns, BY_ACTOR);
                q.push(" AND actor_address > ").push_bind(prefix.to_owned());
                q.push(" AND actor_address < ").push_bind(prefix.to_owned()).push(UPPER);
            }
        } else {
            self.select(q, columns, "");
            if one_actor {
                // The `+` keeps SQLite from `outcomes_by_actor`.
                q.push(" AND +actor_address = ").push_bind(prefix.to_owned());
            }
        }
        q.push(self.order());
    }

    fn select(&self, q: &mut QueryBuilder<Sqlite>, columns: &str, index: &str) {
        q.push(format!("SELECT {columns} FROM outcomes {index} WHERE "));
        // Conditions that a partial index states are literals here, as SQLite cannot prove a parameter. Without a status
        // the condition is left out, so that `outcomes_finished` serves the order.
        if let Some(status) = self.query.status {
            q.push(format!("status = '{}' AND ", status.wire_name()));
        }
        if self.query.open_failures() {
            q.push("retried_by IS NULL AND dismissed_at IS NULL AND ");
        }
        if let Some(id) = &self.query.correlation_id {
            q.push(format!("{CORRELATION_ID} IS NOT NULL AND {CORRELATION_ID} = ")).push_bind(id.clone()).push(" AND ");
        }
        // One bound on each side: SQLite starts at one lower bound and only filters by another. It can derive the bound
        // of the cursor from the condition after it, and 3.54.1 does. A page must not depend on that.
        let since = micros(self.query.earliest());
        let until = self.query.until.map(|until| micros(time::ceil(until)));
        if self.query.newest_first {
            let start = self.after.iter().cloned().chain(until.map(|until| (until, String::new()))).min();
            let (at, id) = start.unwrap_or((i64::MAX, String::new()));
            q.push("finished_at >= ").push_bind(since);
            q.push(" AND finished_at <= ").push_bind(at);
            q.push(" AND (finished_at < ").push_bind(at);
            q.push(" OR (finished_at = ").push_bind(at).push(" AND message_id < ").push_bind(id).push("))");
        } else {
            let (at, id) = self.after.clone().unwrap_or((i64::MIN, String::new()));
            q.push("finished_at >= ").push_bind(since.max(at));
            q.push(" AND (finished_at > ").push_bind(at);
            q.push(" OR (finished_at = ").push_bind(at).push(" AND message_id > ").push_bind(id).push("))");
            if let Some(until) = until {
                q.push(" AND finished_at < ").push_bind(until);
            }
        }
        q.push(" AND (CASE WHEN visible_until IS NULL THEN finished_at > ").push_bind(self.cutoff);
        q.push(" ELSE visible_until > ").push_bind(self.now).push(" END)");
        q.push(" AND substr(actor_address, 1, ").push_bind(prefix_len(self.prefix()));
        q.push(") = ").push_bind(self.prefix().to_owned());
    }

    /// The conditions of the filters that no index serves.
    fn unindexed(&self, q: &mut QueryBuilder<Sqlite>) {
        if let Some(name) = &self.query.message_type {
            q.push(" AND json_extract(envelope, '$.type') = ").push_bind(name.clone());
        }
        if let Some(text) = &self.query.error_contains {
            q.push(" AND instr(error, ").push_bind(text.clone()).push(") > 0");
        }
        if let Some(node) = &self.query.node {
            q.push(" AND node = ").push_bind(node.to_string());
        }
        match self.query.handled {
            Some(true) => q.push(" AND (retried_by IS NOT NULL OR dismissed_at IS NOT NULL)"),
            Some(false) => q.push(" AND retried_by IS NULL AND dismissed_at IS NULL"),
            None => q,
        };
    }

    fn prefix(&self) -> &str {
        listed_prefix(self.query)
    }
}

/// The correlation id of an outcome, as `outcomes_correlation_id` states it.
const CORRELATION_ID: &str = "json_extract(envelope, '$.correlationId')";

/// The address of the one actor that `query` lists, or else its prefix.
fn listed_prefix(query: &OutcomesQuery) -> &str {
    query.address.as_ref().map_or(query.prefix.as_str(), ActorAddress::as_str)
}

/// Whether a page of `query` goes through `outcomes_by_actor` (see [`OutcomePage`]). SQLite keeps no statistics here, so
/// the index is asked whether the rows it could not give in order are few: at most [`SORTED_OUTCOMES`]. When they are
/// more, going by time finds a page of them soon.
pub(super) async fn lists_by_actor(c: &mut SqliteConnection, query: &OutcomesQuery) -> StoreResult<bool> {
    let prefix = listed_prefix(query);
    // Failures are few beside the other outcomes, so their own index is short, however many rows the actors have. A
    // correlation id has its own index too.
    if prefix.is_empty() || query.status == Some(OutcomeStatus::Failed) || query.correlation_id.is_some() {
        return Ok(false);
    }
    // The actor at the very address is read in order and until the page is full, so without a status its rows do not
    // count. With one they do: it may have many rows and none of that status.
    let counted = match (query.address.is_some(), query.status.is_some()) {
        (true, false) => return Ok(true),
        (true, true) => "actor_address = ?1",
        (false, true) => "actor_address >= ?1 AND actor_address < ?1 || char(0x10FFFF)",
        (false, false) => "actor_address > ?1 AND actor_address < ?1 || char(0x10FFFF)",
    };
    let sql = format!("SELECT 1 FROM outcomes INDEXED BY outcomes_by_actor WHERE {counted} LIMIT 1 OFFSET ?2");
    Ok(fetch_optional(c, sqlx::query(AssertSqlSafe(sql)).bind(prefix).bind(SORTED_OUTCOMES)).await?.is_none())
}

/// The page of the pending messages that `filter` takes, from the place `after` on: from the mailboxes in the order of
/// their index, or through the index of the correlation id and sorted; the overdue ones by actor, through `actors_due`,
/// whose rows are all read and sorted.
pub(super) struct PendingPage<'a> {
    pub(super) filter: &'a MessageFilter,
    /// Store now, in microseconds.
    pub(super) now: i64,
    pub(super) after: Option<PendingAfter>,
}

impl PendingPage<'_> {
    /// The page, with one row more than `limit`.
    pub(super) fn page(&self, limit: usize) -> QueryBuilder<Sqlite> {
        let mut q = QueryBuilder::new("");
        let limit = limit as i64 + 1;
        if self.filter.overdue {
            q.push("SELECT ").push(MESSAGE_COLUMNS).push(" FROM (");
            self.due(&mut q, "next_due_at, address");
            q.push(" LIMIT ").push_bind(self.filter.bound().map_or(limit, |bound| bound as i64));
            q.push(
                ") AS due CROSS JOIN messages ON id = (SELECT first.id FROM messages AS first
                    WHERE first.actor_address = due.address ORDER BY first.deliver_at, first.seq LIMIT 1) WHERE true",
            );
            if let Some(id) = &self.filter.correlation_id {
                q.push(" AND correlation_id = ").push_bind(id.clone());
            }
            self.unindexed(&mut q);
            q.push(" ORDER BY due.next_due_at, due.address");
        } else if let Some(bound) = self.filter.bound() {
            q.push("SELECT ").push(MESSAGE_COLUMNS).push(" FROM (");
            self.pending(&mut q, MESSAGE_COLUMNS);
            q.push(" LIMIT ").push_bind(bound as i64).push(") WHERE true");
            self.unindexed(&mut q);
            q.push(" ORDER BY actor_address, deliver_at, seq");
        } else {
            self.pending(&mut q, MESSAGE_COLUMNS);
        }
        q.push(" LIMIT ").push_bind(limit);
        q
    }

    /// The last of the first `bound` rows that the page looks at, when there are as many: its time, its sequence (0 for
    /// an actor) and its address.
    pub(super) fn edge(&self, bound: usize) -> QueryBuilder<Sqlite> {
        let mut q = QueryBuilder::new("");
        if self.filter.overdue {
            self.due(&mut q, "next_due_at AS at, 0 AS seq, address");
        } else {
            self.pending(&mut q, "deliver_at AS at, seq, actor_address AS address");
        }
        q.push(" LIMIT 1 OFFSET ").push_bind(bound as i64 - 1);
        q
    }

    /// The pending messages under the prefix, and of the correlation id, in the order of the mailboxes.
    fn pending(&self, q: &mut QueryBuilder<Sqlite>, columns: &str) {
        let prefix = self.filter.prefix.as_str();
        q.push(format!("SELECT {columns} FROM messages"));
        match &self.filter.correlation_id {
            Some(id) => q
                .push(" INDEXED BY messages_correlation_id WHERE correlation_id IS NOT NULL AND correlation_id = ")
                .push_bind(id.clone())
                .push(" AND"),
            None => q.push(" WHERE"),
        };
        let after = match &self.after {
            Some(PendingAfter::Mailbox(address, at, seq)) => Some((address, *at, *seq)),
            _ => None,
        };
        // The bounds keep the scan of the mailbox index to the range of the prefix; substr() keeps the filter exact.
        let start = after.map_or(prefix, |(address, _, _)| address.as_str().max(prefix));
        q.push(" actor_address >= ").push_bind(start.to_owned());
        q.push(" AND actor_address < ").push_bind(prefix.to_owned()).push(UPPER);
        q.push(" AND substr(actor_address, 1, ")
            .push_bind(prefix_len(prefix))
            .push(") = ")
            .push_bind(prefix.to_owned());
        if let Some((address, at, seq)) = after {
            q.push(" AND (actor_address > ").push_bind(address.clone());
            q.push(" OR (actor_address = ").push_bind(address.clone()).push(" AND (deliver_at > ").push_bind(at);
            q.push(" OR (deliver_at = ").push_bind(at).push(" AND seq > ").push_bind(seq).push("))))");
        }
        q.push(" ORDER BY actor_address, deliver_at, seq");
    }

    /// The `columns` of the actors under the prefix that are due while nobody runs them, the longest due first.
    fn due(&self, q: &mut QueryBuilder<Sqlite>, columns: &str) {
        let prefix = self.filter.prefix.as_str();
        // The conditions of the partial index are literals.
        q.push(format!(
            "SELECT {columns} FROM actors INDEXED BY actors_due
                WHERE next_due_at IS NOT NULL AND paused = 0 AND next_due_at <= "
        ));
        q.push_bind(self.now).push(" AND (lease_owner IS NULL OR lease_until <= ").push_bind(self.now);
        q.push(") AND substr(address, 1, ").push_bind(prefix_len(prefix)).push(") = ").push_bind(prefix.to_owned());
        if let Some(PendingAfter::Overdue(at, address)) = &self.after {
            q.push(" AND (next_due_at > ").push_bind(*at);
            q.push(" OR (next_due_at = ").push_bind(*at).push(" AND address > ").push_bind(address.clone()).push("))");
        }
        q.push(" ORDER BY next_due_at, address");
    }

    /// The condition of the message type, which no index serves.
    fn unindexed(&self, q: &mut QueryBuilder<Sqlite>) {
        if let Some(name) = &self.filter.message_type {
            q.push(" AND type = ").push_bind(name.clone());
        }
    }
}
