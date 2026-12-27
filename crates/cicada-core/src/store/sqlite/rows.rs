//! Mapping between rows and the store model: instants as INTEGER microseconds, JSON as TEXT.

use std::collections::BTreeMap;

use crate::address::{ActorAddress, TypeName};
use crate::retention::Retention;
use crate::retry::RetryPolicy;
use crate::store::projection::Life;
use crate::store::support;
use crate::store::{
    ActorRecord, EndedWake, Message, MessageId, NextTurn, NodeId, NodeRecord, OutcomeRecord, OutcomeStatus,
    PendingWake, RunningTurn, StoreError, StoreResult, TypeDef, WorkerRecord,
};
use crate::time::{self, Timestamp};
use serde_json::Value;
use sqlx::sqlite::SqliteRow;
use sqlx::{Decode, Row, Sqlite, Type};

/// The value of column `name`; a value of the wrong type is corrupt data.
pub(crate) fn col<'r, T: Decode<'r, Sqlite> + Type<Sqlite>>(row: &'r SqliteRow, name: &str) -> StoreResult<T> {
    row.try_get(name).map_err(|e| StoreError::Corrupt(format!("column {name}: {e}")))
}

pub(crate) fn micros(instant: Timestamp) -> i64 {
    time::to_micros(instant)
}

pub(crate) fn instant(micros: i64) -> Timestamp {
    time::from_micros(micros)
}

/// Compact JSON text.
pub(crate) fn json(value: &Value) -> String {
    value.to_string()
}

pub(crate) fn parse_json(text: &str, what: &str) -> StoreResult<Value> {
    serde_json::from_str(text).map_err(|e| StoreError::Corrupt(format!("{what} is not JSON: {e}")))
}

/// The stored labels of an actor (ADR 0098), a JSON object of name to value.
pub(crate) fn labels(text: &str) -> StoreResult<BTreeMap<String, String>> {
    serde_json::from_str(text).map_err(|e| StoreError::Corrupt(format!("labels are not an object of strings: {e}")))
}

/// The JSON text of `labels`, as the `labels` column holds them.
pub(crate) fn labels_json(labels: &BTreeMap<String, String>) -> String {
    serde_json::to_string(labels).expect("a map of strings is JSON")
}

pub(crate) fn address(text: &str) -> StoreResult<ActorAddress> {
    ActorAddress::parse(text).map_err(|e| StoreError::Corrupt(format!("stored address '{text}': {e}")))
}

pub(crate) fn type_name(text: &str) -> StoreResult<TypeName> {
    TypeName::parse(text).map_err(|e| StoreError::Corrupt(format!("stored type name '{text}': {e}")))
}

pub(crate) fn message_id(id: String) -> StoreResult<MessageId> {
    MessageId::new(id).map_err(|e| StoreError::Corrupt(e.to_string()))
}

fn count(value: i64, what: &str) -> StoreResult<u32> {
    u32::try_from(value).map_err(|_| StoreError::Corrupt(format!("{what} out of range: {value}")))
}

pub(crate) fn type_def(row: &SqliteRow) -> StoreResult<TypeDef> {
    Ok(TypeDef {
        name: type_name(&col::<String>(row, "name")?)?,
        contract: parse_json(&col::<String>(row, "contract")?, "contract")?,
        contract_hash: col(row, "contract_hash")?,
        version: count(col(row, "version")?, "type version")?,
        base_version: count(col(row, "base_version")?, "type base version")?,
    })
}

pub(crate) fn actor_record(row: &SqliteRow) -> StoreResult<ActorRecord> {
    Ok(ActorRecord {
        address: address(&col::<String>(row, "address")?)?,
        state: parse_json(&col::<String>(row, "state")?, "state")?,
        version: col(row, "version")?,
        created_at: instant(col(row, "created_at")?),
        paused: col::<i64>(row, "paused")? != 0,
        parent: col::<Option<String>>(row, "parent")?.map(|p| address(&p)).transpose()?,
        pinned_to: col::<Option<String>>(row, "pinned_to")?.map(node_id).transpose()?,
        labels: labels(&col::<String>(row, "labels")?)?,
        last_turn_at: col::<Option<i64>>(row, "last_turn_at")?.map(instant),
    })
}

/// The life of an actor's row, whose columns are `life` and `created_at`.
pub(crate) fn life(row: &SqliteRow) -> StoreResult<Life> {
    Ok(Life { id: col(row, "life")?, created_at: instant(col(row, "created_at")?) })
}

pub(crate) fn node_id(id: String) -> StoreResult<NodeId> {
    NodeId::new(id).map_err(|e| StoreError::Corrupt(e.to_string()))
}

pub(crate) fn node_record(row: &SqliteRow) -> StoreResult<NodeRecord> {
    Ok(NodeRecord {
        id: node_id(col(row, "id")?)?,
        hosted: support::hosted_from_json(&parse_json(&col::<String>(row, "hosted")?, "hosted types")?)?,
        started_at: instant(col(row, "started_at")?),
        last_seen: instant(col(row, "last_seen")?),
        hostname: col(row, "hostname")?,
        cicada_version: col(row, "cicada_version")?,
        label: col(row, "label")?,
        settings: col::<Option<String>>(row, "settings")?
            .and_then(|text| serde_json::from_str(&text).ok())
            .and_then(support::node_settings_from_json),
    })
}

/// A row of the columns `id, hosted, first_seen, last_seen, about` of `workers`.
pub(crate) fn worker_record(row: &SqliteRow) -> StoreResult<WorkerRecord> {
    Ok(WorkerRecord {
        id: node_id(col(row, "id")?)?,
        hosted: support::hosted_from_json(&parse_json(&col::<String>(row, "hosted")?, "hosted types")?)?,
        first_seen: instant(col(row, "first_seen")?),
        last_seen: instant(col(row, "last_seen")?),
        about: col::<Option<String>>(row, "about")?
            .and_then(|text| serde_json::from_str(&text).ok())
            .and_then(support::worker_about_from_json),
    })
}

/// A row of the columns `address, lease_message, lease_owner, lease_until, claimed_at, cancel_requested`.
pub(crate) fn running_turn(row: &SqliteRow) -> StoreResult<RunningTurn> {
    Ok(RunningTurn {
        actor: address(&col::<String>(row, "address")?)?,
        message_id: message_id(col(row, "lease_message")?)?,
        node: node_id(col(row, "lease_owner")?)?,
        lease_until: instant(col(row, "lease_until")?),
        started_at: col::<Option<i64>>(row, "claimed_at")?.map(instant),
        cancel_requested: col::<i64>(row, "cancel_requested")? != 0,
    })
}

/// A `messages` row. A retry or retention policy this version cannot decode reads as no policy, so that it cannot
/// break claims.
pub(crate) fn message(row: &SqliteRow) -> StoreResult<Message> {
    let id: String = col(row, "id")?;
    let source = format!("message {id}");
    Ok(Message {
        to: address(&col::<String>(row, "actor_address")?)?,
        from: col::<Option<String>>(row, "sender")?.map(|s| address(&s)).transpose()?,
        message_type: col(row, "type")?,
        payload: parse_json(&col::<String>(row, "payload")?, "payload")?,
        deliver_at: instant(col(row, "deliver_at")?),
        correlation_id: col(row, "correlation_id")?,
        headers: support::headers_from_json(&parse_json(&col::<String>(row, "headers")?, "headers")?)?,
        seq: col(row, "seq")?,
        attempt: count(col(row, "attempt")?, "attempt")?,
        failures: count(col(row, "failures")?, "failures")?,
        lost_claims: count(col(row, "lost_claims")?, "lost_claims")?,
        last_error: col(row, "last_error")?,
        retry: col::<Option<String>>(row, "retry_policy")?.and_then(|t| RetryPolicy::from_stored_text(&t, &source)),
        caused_by: col::<Option<String>>(row, "caused_by")?.map(message_id).transpose()?,
        retention: col::<Option<String>>(row, "retention_policy")?
            .and_then(|t| Retention::from_stored_text(&t, &source)),
        notification: col::<i64>(row, "notification")? != 0,
        id: message_id(id)?,
    })
}

fn outcome_status(text: &str) -> StoreResult<OutcomeStatus> {
    OutcomeStatus::from_wire_name(text).ok_or_else(|| StoreError::Corrupt(format!("unknown outcome status '{text}'")))
}

/// A row of the statement of `next_turns`.
pub(crate) fn next_turn(row: &SqliteRow) -> StoreResult<(ActorAddress, NextTurn)> {
    let wake = match col::<Option<i64>>(row, "deliver_at")? {
        Some(deliver_at) => Some(PendingWake {
            deliver_at: instant(deliver_at),
            failures: count(col(row, "failures")?, "failures")?,
            last_error: col(row, "last_error")?,
        }),
        None => None,
    };
    let ended = match col::<Option<String>>(row, "message_id")? {
        Some(id) => Some(EndedWake {
            message: message_id(id)?,
            status: outcome_status(&col::<String>(row, "status")?)?,
            error: col(row, "error")?,
            finished_at: instant(col(row, "finished_at")?),
            retried: col(row, "retried")?,
        }),
        None => None,
    };
    let (version, paused, running) = (col(row, "version")?, col(row, "paused")?, col(row, "running")?);
    Ok((address(&col::<String>(row, "address")?)?, NextTurn { version, paused, running, wake, ended }))
}

pub(crate) fn outcome(row: &SqliteRow) -> StoreResult<OutcomeRecord> {
    Ok(OutcomeRecord {
        message_id: message_id(col(row, "message_id")?)?,
        actor: address(&col::<String>(row, "actor_address")?)?,
        status: outcome_status(&col::<String>(row, "status")?)?,
        error: col(row, "error")?,
        finished_at: instant(col(row, "finished_at")?),
        envelope: support::envelope_from_json(&parse_json(&col::<String>(row, "envelope")?, "envelope")?)?,
        retried_by: col::<Option<String>>(row, "retried_by")?.map(message_id).transpose()?,
        dismissed_at: col::<Option<i64>>(row, "dismissed_at")?.map(instant),
        node: col::<Option<String>>(row, "node")?.map(node_id).transpose()?,
        started_at: col::<Option<i64>>(row, "started_at")?.map(instant),
    })
}
