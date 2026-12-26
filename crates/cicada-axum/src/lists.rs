//! The read of a list over HTTP that a ready-made projection keeps: the flow runs of `cicada-actors` and the container
//! jobs of `cicada-containers`. Both have the filter `type`, and are ordered by the creation of their actors in
//! milliseconds.

use axum::http::StatusCode;
use cicada::TypeName;
use cicada::api::problem_types;
use cicada::projection::{Projection, RowsQuery};
use cicada::runtime::ActorSystem;

use crate::problem::{ApiError, ApiProblem};
use crate::request::Params;

/// A read of the list `P` with the parameters `type`, `prefix` and `label`, and the range of its order in those named
/// `since` and `until`. A node that does not declare it is a `404` that says so with `what` it lists, such as `flow
/// runs`, and the line `declares` that adds it.
pub fn listed<P: Projection>(
    system: &ActorSystem,
    params: &Params,
    (what, declares): (&str, &str),
    (since, until): (&str, &str),
) -> Result<RowsQuery<P>, ApiError> {
    if system.projection(P::NAME).is_none() {
        let why = format!(
            "This node keeps no list of {what}: its host declares the projection {} with `{declares}`",
            P::NAME
        );
        let missing = problem_types::NO_SUCH_PROJECTION;
        return Err(ApiProblem::new(StatusCode::NOT_FOUND, missing, "No such projection", why).into());
    }
    let (filter, _) = params.actor_filter()?;
    let mut types: Vec<&str> = params.all("type").collect();
    for name in &types {
        TypeName::parse(name).map_err(|e| ApiProblem::bad_request(format!("type: {e}")))?;
    }
    // A prefix of one type reads the rows of that type alone, which the store finds by its index.
    if types.is_empty()
        && let Some((name, _)) = filter.prefix.split_once('/')
        && TypeName::parse(name).is_ok()
    {
        types.push(name);
    }
    // No other version: a page would mix two forms of the row.
    let mut query = system.rows::<P>().version(P::VERSION);
    if !types.is_empty() {
        query = query.filter_any("type", types);
    }
    for (name, value) in &filter.labels {
        query = query.label(name, value);
    }
    let at = |name| params.instant(name).map(|at| at.map(|at| at.timestamp_millis()));
    let (since, until) = (at(since)?.unwrap_or(i64::MIN), at(until)?.unwrap_or(i64::MAX));
    Ok(query.prefix(filter.prefix).ord(since..until))
}

/// `query` in the `order` of the parameters, the newest first by default, after their `cursor`.
pub fn paged<P>(mut query: RowsQuery<P>, params: &Params) -> Result<RowsQuery<P>, ApiError> {
    if params.get("order").is_none() || params.descending()? {
        query = query.descending();
    }
    Ok(match params.cursor() {
        Some(cursor) => query.after(cursor),
        None => query,
    })
}
