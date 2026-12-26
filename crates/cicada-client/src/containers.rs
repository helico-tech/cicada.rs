//! The container routes, `/containers` and `/containers/{type}/{key}` (ADR 0132): container jobs by address, for a
//! caller without the job's type.

use cicada::ActorAddress;
use cicada::api::containers::{ContainerJobStatus, ContainerPage, ContainerView};
use cicada::api::problem_types;
use cicada::time::{Timestamp, format_instant};
use reqwest::{Method, StatusCode};

use super::{ActorClient, ClientResult};

/// The filters, order and page of [`ActorClient::list_containers`]: the container jobs of every type, newest first,
/// until set otherwise.
///
/// ```no_run
/// # async fn example(actors: cicada_client::ActorClient) -> cicada_client::ClientResult<()> {
/// use cicada::api::containers::ContainerJobStatus;
/// use cicada_client::ContainersQuery;
///
/// let query = ContainersQuery::new().status(ContainerJobStatus::Failed).status(ContainerJobStatus::TimedOut);
/// for job in actors.list_containers(&query).await?.items {
///     println!("{}: exit code {:?}", job.address, job.code);
/// }
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainersQuery {
    query: Vec<(&'static str, String)>,
    cursor: Option<String>,
    limit: Option<usize>,
}

impl ContainersQuery {
    /// The newest jobs of every type, in the server's default page size.
    pub fn new() -> Self {
        Self::default()
    }

    fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.query.push((name, value.into()));
        self
    }

    /// Only jobs of the type `name`. Repeat it for more: a job of any of them.
    pub fn job_type(self, name: impl Into<String>) -> Self {
        self.with("type", name)
    }

    /// Only jobs of `status`. Repeat it for more: a job of any of them.
    pub fn status(self, status: ContainerJobStatus) -> Self {
        self.with("status", status.name())
    }

    /// Only jobs whose address starts with `prefix`. Set it once.
    pub fn prefix(self, prefix: impl Into<String>) -> Self {
        self.with("prefix", prefix)
    }

    /// Only jobs with the label `name` of `value`. Repeat it for more, all of which a job must have.
    pub fn label(self, name: &str, value: &str) -> Self {
        self.with("label", format!("{name}={value}"))
    }

    /// Only jobs that were created at or after `since`, in whole milliseconds. Set it once.
    pub fn created_since(self, since: Timestamp) -> Self {
        self.with("createdSince", format_instant(since))
    }

    /// Only jobs that were created before `until`, in whole milliseconds. Set it once.
    pub fn created_until(self, until: Timestamp) -> Self {
        self.with("createdUntil", format_instant(until))
    }

    /// The oldest jobs first.
    pub fn oldest_first(self) -> Self {
        self.with("order", "asc")
    }

    /// The jobs after `cursor`, the `next` of the page before, read with the same filters and order.
    pub fn after(mut self, cursor: impl Into<String>) -> Self {
        self.cursor = Some(cursor.into());
        self
    }

    /// At most `limit` jobs, 1 to 1,000; the server's default, 100, when not set.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    fn query(&self) -> Vec<(&'static str, String)> {
        let cursor = self.cursor.clone().map(|cursor| ("cursor", cursor));
        let limit = self.limit.map(|limit| ("limit", limit.to_string()));
        self.query.iter().cloned().chain(cursor).chain(limit).collect()
    }
}

/// Container jobs of any type that the server knows. The server must have the container routes
/// (`cicada_containers::ContainerRoutes`), or each call is a [`ClientError::Api`](crate::ClientError::Api) with a `404`
/// whose problem type is `about:blank`.
impl ActorClient {
    /// One page of the container jobs of every type (`GET /containers`), without their requests.
    /// [`ContainerPage::complete`] is false while the server still builds the list. A server that declares no
    /// `cicada_containers::ContainerJobs` is an error with `404 no-such-projection`; a cursor from before an upgrade
    /// that rebuilt the list is one with `409 projection-version-changed`: read again from the first page.
    pub async fn list_containers(&self, query: &ContainersQuery) -> ClientResult<ContainerPage> {
        self.call(Method::GET, self.url("/containers", &query.query())?, None).await?.ok()
    }

    /// The container job at `job` (`GET /containers/{path}`): its end, and where the server reads its log; `None` when
    /// it does not exist. A type that is not registered, or is no container job, is an error with `404 no-such-type`.
    pub async fn get_container(&self, job: &ActorAddress) -> ClientResult<Option<ContainerView>> {
        let answer = self.call(Method::GET, self.url(&format!("/containers/{job}"), &[])?, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_INSTANCE),
            _ => Err(answer.failure()),
        }
    }
}
