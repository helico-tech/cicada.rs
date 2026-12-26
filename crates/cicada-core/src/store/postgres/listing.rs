//! The statements of the listings of outcomes and of pending messages. A page of either is up to three selects: the
//! rows that an index gives in the order of the listing, the page of those that pass the filters without an index, and
//! the edge, the last of the rows that a page looks at (ADR 0130). [`planned`] runs them.

use sqlx::postgres::PgArguments;
use sqlx::query::Query;
use sqlx::{Postgres, QueryBuilder};

use super::store::{MESSAGE_COLUMNS, OUTCOME_COLUMNS, lower_bound, upper_bound};
use crate::address::ActorAddress;
use crate::store::support::PendingAfter;
use crate::store::{MessageFilter, OutcomesQuery};
use crate::time::{self, Timestamp};

/// The statement `q`, which PostgreSQL plans with its values at every execution. A statement that stays prepared gets one
/// plan for all values after some executions, and that one does not know that a limit is small: it then reads and sorts
/// the whole table for each page (ADR 0130).
pub(super) fn planned(q: &mut QueryBuilder<Postgres>) -> Query<'_, Postgres, PgArguments> {
    q.build().persistent(false)
}

/// The actors whose rows one select of a listing reads.
#[derive(Clone, Copy)]
enum Of {
    /// The one at an address, whose rows its index gives in order.
    Actor,
    /// Those whose address is longer than the prefix.
    Longer,
    /// Those under the prefix.
    Prefix,
}

/// The page of the outcomes that `query` asks for, from the place `after` on.
///
/// For the actor at an address `outcomes_by_actor` gives the rows in order. A prefix that can be an address is read as
/// two selects: the actor at that very address apart from those whose address is longer (`order/71` for `order/7`), so a
/// page of its rows reads no more than a page. For the others, and for any other prefix, the planner chooses. A
/// correlation id is read through its own index and sorted.
pub(super) struct OutcomePage<'a> {
    pub(super) query: &'a OutcomesQuery,
    /// The store time before which outcomes are past the retention, and now.
    pub(super) cutoff: Timestamp,
    pub(super) now: Timestamp,
    pub(super) after: Option<(i64, String)>,
}

impl OutcomePage<'_> {
    /// The page, with one row more than `limit`.
    pub(super) fn page(&self, limit: usize) -> QueryBuilder<Postgres> {
        let limit = limit as i64 + 1;
        let mut q = QueryBuilder::new("");
        match self.query.bound() {
            None => self.rows(&mut q, OUTCOME_COLUMNS, limit),
            Some(bound) => {
                q.push("SELECT ").push(OUTCOME_COLUMNS).push(" FROM (");
                self.rows(&mut q, OUTCOME_COLUMNS, bound as i64);
                q.push(") AS looked WHERE true");
                self.unindexed(&mut q);
                q.push(self.order()).push(" LIMIT ").push_bind(limit);
            }
        }
        q
    }

    /// The last of the first `bound` rows that the page looks at, when there are as many.
    pub(super) fn edge(&self, bound: usize) -> QueryBuilder<Postgres> {
        let mut q = QueryBuilder::new("SELECT finished_at, message_id FROM (");
        self.rows(&mut q, "finished_at, message_id", bound as i64);
        q.push(") AS looked").push(self.order()).push(" OFFSET ").push_bind(bound as i64 - 1);
        q
    }

    fn order(&self) -> &'static str {
        if self.query.newest_first {
            " ORDER BY finished_at DESC, message_id DESC"
        } else {
            " ORDER BY finished_at, message_id"
        }
    }

    /// The `columns` of the first `limit` rows that an index gives, in the order of the listing.
    fn rows(&self, q: &mut QueryBuilder<Postgres>, columns: &str, limit: i64) {
        let one = |q: &mut QueryBuilder<Postgres>, of| {
            self.select(q, columns, of);
            q.push(self.order()).push(" LIMIT ").push_bind(limit);
        };
        if self.query.address.is_some() {
            one(q, Of::Actor);
        } else if self.query.correlation_id.is_none() && ActorAddress::parse(&self.query.prefix).is_ok() {
            q.push("(");
            one(q, Of::Actor);
            q.push(") UNION ALL (");
            one(q, Of::Longer);
            q.push(")").push(self.order()).push(" LIMIT ").push_bind(limit);
        } else {
            one(q, Of::Prefix);
        }
    }

    fn select(&self, q: &mut QueryBuilder<Postgres>, columns: &str, of: Of) {
        q.push(format!("SELECT {columns} FROM "));
        match &self.query.correlation_id {
            // `OFFSET 0` makes the planner read the rows of the id by themselves. Otherwise it may walk all outcomes in
            // the order of the page, and hope to meet some of the id soon.
            Some(id) => {
                q.push(format!("(SELECT {OUTCOME_COLUMNS}, visible_until FROM outcomes WHERE "));
                push_same_id(q, "envelope->>'correlationId'", id);
                q.push(" OFFSET 0) AS one")
            }
            None => q.push("outcomes"),
        };
        let since = lower_bound(time::truncate(self.query.earliest()));
        q.push(" WHERE finished_at >= ").push_bind(since);
        if let Some(until) = self.query.until {
            q.push(" AND finished_at < ").push_bind(lower_bound(time::ceil(until)));
        }
        q.push(" AND (CASE WHEN visible_until IS NULL THEN finished_at > ").push_bind(self.cutoff);
        q.push(" ELSE visible_until > ").push_bind(self.now).push(" END)");
        // Conditions that a partial index states are literals here, as the planner cannot prove a parameter.
        if let Some(status) = self.query.status {
            q.push(format!(" AND status = '{}'", status.wire_name()));
        }
        if self.query.open_failures() {
            q.push(" AND retried_by IS NULL AND dismissed_at IS NULL");
        }
        let prefix = self.query.address.as_ref().map_or(self.query.prefix.as_str(), ActorAddress::as_str);
        push_actors(q, "actor_address", prefix, of);
        if let Some((at, id)) = &self.after {
            let beyond = if self.query.newest_first { "<" } else { ">" };
            q.push(format!(" AND (finished_at, message_id) {beyond} ("));
            q.push_bind(lower_bound(time::from_micros(*at))).push(", ").push_bind(id.clone()).push(")");
        }
    }

    /// The conditions of the filters that no index serves.
    fn unindexed(&self, q: &mut QueryBuilder<Postgres>) {
        if let Some(name) = &self.query.message_type {
            q.push(" AND envelope->>'type' = ").push_bind(name.clone());
        }
        if let Some(text) = &self.query.error_contains {
            q.push(" AND strpos(error, ").push_bind(text.clone()).push(") > 0");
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
}

/// Adds the condition that `column`, as its index states it, holds the correlation id `id`: the index has only a digest
/// of it, which another id can share.
fn push_same_id(q: &mut QueryBuilder<Postgres>, column: &str, id: &str) {
    q.push(format!("hashtextextended({column}, 0) = hashtextextended(")).push_bind(id.to_owned());
    q.push(format!(", 0) AND {column} = ")).push_bind(id.to_owned());
}

/// Adds the condition of the actors `of` the address or prefix `prefix`, on `column`.
fn push_actors(q: &mut QueryBuilder<Postgres>, column: &str, prefix: &str, of: Of) {
    if let Of::Actor = of {
        q.push(format!(" AND {column} = ")).push_bind(prefix.to_owned());
        return;
    }
    let from = if let Of::Longer = of { ">" } else { ">=" };
    q.push(format!(" AND {column} {from} ")).push_bind(prefix.to_owned());
    q.push(format!(" AND {column} < ")).push_bind(upper_bound(prefix));
    q.push(format!(" AND starts_with({column}, ")).push_bind(prefix.to_owned()).push(")");
}

/// The page of the pending messages that `filter` takes, from the place `after` on: from the mailboxes in the order of
/// their index, or through the index of the correlation id and sorted; the overdue ones by actor, through `actors_due`.
pub(super) struct PendingPage<'a> {
    pub(super) filter: &'a MessageFilter,
    pub(super) now: Timestamp,
    pub(super) after: Option<PendingAfter>,
}

impl PendingPage<'_> {
    /// The page, with one row more than `limit`.
    pub(super) fn page(&self, limit: usize) -> QueryBuilder<Postgres> {
        let limit = limit as i64 + 1;
        let looked = self.filter.bound().map_or(limit, |bound| bound as i64);
        let mut q = QueryBuilder::new("");
        if self.filter.overdue {
            q.push("SELECT ").push(MESSAGE_COLUMNS).push(" FROM (");
            self.due(&mut q, "next_due_at AS at, address", looked);
            q.push(") AS due CROSS JOIN LATERAL (SELECT ");
            q.push(MESSAGE_COLUMNS).push(
                " FROM messages WHERE actor_address = due.address ORDER BY deliver_at, seq LIMIT 1) AS first WHERE true",
            );
            if let Some(id) = &self.filter.correlation_id {
                q.push(" AND correlation_id = ").push_bind(id.clone());
            }
            self.unindexed(&mut q);
            q.push(" ORDER BY due.at, due.address LIMIT ").push_bind(limit);
        } else if self.filter.bound().is_some() {
            q.push("SELECT ").push(MESSAGE_COLUMNS).push(" FROM (");
            self.pending(&mut q, MESSAGE_COLUMNS, looked);
            q.push(") AS looked WHERE true");
            self.unindexed(&mut q);
            q.push(" ORDER BY actor_address, deliver_at, seq LIMIT ").push_bind(limit);
        } else {
            self.pending(&mut q, MESSAGE_COLUMNS, limit);
        }
        q
    }

    /// The last of the first `bound` rows that the page looks at, when there are as many: its time, its sequence (0 for
    /// an actor) and its address.
    pub(super) fn edge(&self, bound: usize) -> QueryBuilder<Postgres> {
        let mut q = QueryBuilder::new("SELECT at, seq, address FROM (");
        if self.filter.overdue {
            self.due(&mut q, "next_due_at AS at, 0::bigint AS seq, address", bound as i64);
            q.push(") AS looked ORDER BY at, address OFFSET ");
        } else {
            self.pending(&mut q, "deliver_at AS at, seq, actor_address AS address", bound as i64);
            q.push(") AS looked ORDER BY address, at, seq OFFSET ");
        }
        q.push_bind(bound as i64 - 1);
        q
    }

    /// The first `limit` pending messages under the prefix, and of the correlation id, in the order of the mailboxes: a
    /// range on `actor_address` walks their index in order, without a sort.
    fn pending(&self, q: &mut QueryBuilder<Postgres>, columns: &str, limit: i64) {
        q.push(format!("SELECT {columns} FROM "));
        match &self.filter.correlation_id {
            // `OFFSET 0`: see `OutcomePage::select`.
            Some(id) => {
                q.push(format!("(SELECT {MESSAGE_COLUMNS} FROM messages WHERE "));
                push_same_id(q, "correlation_id", id);
                q.push(" OFFSET 0) AS one")
            }
            None => q.push("messages"),
        };
        q.push(" WHERE true");
        push_actors(q, "actor_address", &self.filter.prefix, Of::Prefix);
        if let Some(PendingAfter::Mailbox(address, at, seq)) = &self.after {
            q.push(" AND (actor_address, deliver_at, seq) > (").push_bind(address.clone());
            q.push(", ").push_bind(lower_bound(time::from_micros(*at))).push(", ").push_bind(*seq).push(")");
        }
        q.push(" ORDER BY actor_address, deliver_at, seq LIMIT ").push_bind(limit);
    }

    /// The `columns` of the first `limit` actors under the prefix that are due while nobody runs them, the longest due
    /// first.
    fn due(&self, q: &mut QueryBuilder<Postgres>, columns: &str, limit: i64) {
        q.push(format!("SELECT {columns} FROM actors WHERE NOT paused AND next_due_at <= "));
        q.push_bind(self.now).push(" AND (lease_owner IS NULL OR lease_until <= ").push_bind(self.now).push(")");
        push_actors(q, "address", &self.filter.prefix, Of::Prefix);
        if let Some(PendingAfter::Overdue(at, address)) = &self.after {
            q.push(" AND (next_due_at, address) > (").push_bind(lower_bound(time::from_micros(*at)));
            q.push(", ").push_bind(address.clone()).push(")");
        }
        q.push(" ORDER BY next_due_at, address LIMIT ").push_bind(limit);
    }

    /// The condition of the message type, which no index serves.
    fn unindexed(&self, q: &mut QueryBuilder<Postgres>) {
        if let Some(name) = &self.filter.message_type {
            q.push(" AND type = ").push_bind(name.clone());
        }
    }
}
