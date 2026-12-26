//! Projections (ADR 0102): the reads [`ActorClient::projections`], [`ActorClient::undeclared_projections`],
//! [`ActorClient::rows`] and [`ActorClient::projection_schema`], and the removal [`ActorClient::remove_projection`];
//! the hints [`ActorClient::projection_changes`] are read with the actor change hints.

use cicada::address::percent;
use cicada::api::{
    ProjectionListView, ProjectionRowsView, ProjectionSchemaView, ProjectionView, RemoveProjectionResponse,
    StoredProjectionView, problem_types,
};
use cicada::projection::RemoveProjectionResult;
use reqwest::{Method, StatusCode};

use crate::{ActorClient, Answer, ClientResult, check_segment};

/// The filters, order and page of [`ActorClient::rows`].
///
/// ```no_run
/// # async fn example(actors: cicada_client::ActorClient) -> cicada_client::ClientResult<()> {
/// use cicada_client::RowsQuery;
///
/// let query = RowsQuery::new().filter("repo", "monorepo").limit(50);
/// if let Some(page) = actors.rows("code-findings", &query).await? {
///     if let Some(next) = page.next {
///         let more = actors.rows("code-findings", &query.after(next)).await?;
///     }
/// }
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowsQuery {
    filters: Vec<(String, String)>,
    descending: bool,
    cursor: Option<String>,
    limit: Option<usize>,
}

impl RowsQuery {
    /// The first page of every row, in the server's default page size.
    pub fn new() -> Self {
        Self::default()
    }

    /// Only rows whose field `field`, one of the projection's filters, is `value`. The server refuses a field it does
    /// not declare as a filter, or one given twice, with `400`.
    pub fn filter(mut self, field: impl Into<String>, value: impl Into<String>) -> Self {
        self.filters.push((field.into(), value.into()));
        self
    }

    /// The rows in the reverse order.
    pub fn descending(mut self) -> Self {
        self.descending = true;
        self
    }

    /// The rows after `cursor`, the `next` of the page before, read with the same filters and order.
    pub fn after(mut self, cursor: impl Into<String>) -> Self {
        self.cursor = Some(cursor.into());
        self
    }

    /// At most `limit` rows, 1 to 1,000; the server's default, 100, when not set.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    fn query(&self) -> Vec<(&'static str, String)> {
        let mut query: Vec<_> = self.filters.iter().map(|(f, v)| ("filter", format!("{f}={v}"))).collect();
        if self.descending {
            query.push(("order", "desc".to_owned()));
        }
        if let Some(cursor) = &self.cursor {
            query.push(("cursor", cursor.clone()));
        }
        if let Some(limit) = self.limit {
            query.push(("limit", limit.to_string()));
        }
        query
    }
}

impl ActorClient {
    /// Every projection the server declares, with its status on that server (`GET /projections`).
    pub async fn projections(&self) -> ClientResult<Vec<ProjectionView>> {
        Ok(self.projection_list().await?.items)
    }

    /// Every stored projection that the server does not declare, by name, with its stored versions (`GET
    /// /projections`): what a removed or renamed projection left behind. [`Self::remove_projection`] removes one, once
    /// no node declares it: the server does not know what the other nodes declare.
    pub async fn undeclared_projections(&self) -> ClientResult<Vec<StoredProjectionView>> {
        Ok(self.projection_list().await?.undeclared)
    }

    /// [`Self::projections`] and [`Self::undeclared_projections`] of one answer, so of one server (`GET /projections`).
    pub async fn projection_list(&self) -> ClientResult<ProjectionListView> {
        self.call(Method::GET, self.url("/projections", &[])?, None).await?.ok()
    }

    /// One page of the rows of the projection `name` (`GET /projections/{name}`), or `None` when the server declares
    /// no projection of that name. A cursor of a version that is no longer read fails with the problem
    /// [`PROJECTION_VERSION_CHANGED`](problem_types::PROJECTION_VERSION_CHANGED): read again from the first page. A
    /// server without the projection routes answers a plain `404`, an error.
    pub async fn rows(&self, name: &str, query: &RowsQuery) -> ClientResult<Option<ProjectionRowsView>> {
        let url = self.url(&projection_path(name)?, &query.query())?;
        declared(self.call(Method::GET, url, None).await?)
    }

    /// The JSON Schema of a row of the projection `name` and the version it belongs to, the server's
    /// (`GET /projections/{name}/schema`), or `None` when the server declares no projection of that name.
    pub async fn projection_schema(&self, name: &str) -> ClientResult<Option<ProjectionSchemaView>> {
        let url = self.url(&format!("{}/schema", projection_path(name)?), &[])?;
        declared(self.call(Method::GET, url, None).await?)
    }

    /// Removes every stored version of the projection `name`, with its rows (`DELETE /projections/{name}`):
    /// [`RemoveProjectionResult::Removed`] with the count of versions (`200`), [`RemoveProjectionResult::Absent`] when
    /// none is stored (`404 no-such-projection`), or [`RemoveProjectionResult::Declared`] while the server declares it
    /// (`409 projection-declared`). A server without the route answers a plain `404`, an error. Another node that still
    /// declares the projection builds it again at its next scan.
    pub async fn remove_projection(&self, name: &str) -> ClientResult<RemoveProjectionResult> {
        let answer = self.call(Method::DELETE, self.url(&projection_path(name)?, &[])?, None).await?;
        match answer.status {
            StatusCode::OK => {
                let removed: RemoveProjectionResponse = answer.decode()?;
                Ok(RemoveProjectionResult::Removed { versions: removed.versions })
            }
            StatusCode::NOT_FOUND => {
                answer.absent::<()>(problem_types::NO_SUCH_PROJECTION).map(|_| RemoveProjectionResult::Absent)
            }
            StatusCode::CONFLICT if answer.problem().problem_type == problem_types::PROJECTION_DECLARED => {
                Ok(RemoveProjectionResult::Declared)
            }
            _ => Err(answer.failure()),
        }
    }
}

pub(crate) fn projection_path(name: &str) -> ClientResult<String> {
    check_segment(name, &format!("Projection {name}"))?;
    Ok(format!("/projections/{}", percent::encode(name)))
}

/// The body of `answer`, or `None` for the API's `404 no-such-projection`.
fn declared<T: serde::de::DeserializeOwned>(answer: Answer) -> ClientResult<Option<T>> {
    match answer.status {
        StatusCode::OK => answer.decode().map(Some),
        StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_PROJECTION),
        _ => Err(answer.failure()),
    }
}
