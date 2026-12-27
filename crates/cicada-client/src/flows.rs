//! The flow routes, `/flows/{type}/{key}` (ADR 0122), the list `/flows` (ADR 0128) and the calls on many runs (ADR
//! 0136): runs by address and JSON, for a caller without the flow's type.

use std::time::Duration;

use cicada::ActorAddress;
use cicada::api::flows::{
    BulkCancelFlowRunsRequest, BulkFlowRunsResponse, BulkRetryFlowRunsRequest, FlowRunInclude, FlowRunPage,
    FlowRunStatus, FlowRunView, RetryFlowRunResponse, SignalFlowRunRequest, StartFlowRunRequest, StartFlowRunResponse,
};
use cicada::api::problem_types;
use cicada::store::MessageId;
use cicada::time::{Timestamp, format_duration, format_instant};
use reqwest::{Method, StatusCode};
use serde_json::Value;

use super::{ActorClient, Answer, ClientResult, encode, receipt};
use crate::SendReceipt;

/// The filters, order and page of [`ActorClient::list_runs`]: the runs of every flow, newest first, until set
/// otherwise.
///
/// ```no_run
/// # async fn example(actors: cicada_client::ActorClient) -> cicada_client::ClientResult<()> {
/// use cicada::api::flows::FlowRunStatus;
/// use cicada_client::FlowRunsQuery;
///
/// let query = FlowRunsQuery::new().flow_type("flows.onboarding").status(FlowRunStatus::Failed);
/// for run in actors.list_runs(&query).await?.items {
///     println!("{}: {}", run.run, run.failure.unwrap_or_default());
/// }
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlowRunsQuery {
    query: Vec<(&'static str, String)>,
    cursor: Option<String>,
    limit: Option<usize>,
}

impl FlowRunsQuery {
    /// The newest runs of every flow, in the server's default page size.
    pub fn new() -> Self {
        Self::default()
    }

    fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.query.push((name, value.into()));
        self
    }

    /// Only runs of the flow `name`. Repeat it for more: a run of any of them.
    pub fn flow_type(self, name: impl Into<String>) -> Self {
        self.with("type", name)
    }

    /// Only runs of `status`. Repeat it for more: a run of any of them.
    pub fn status(self, status: FlowRunStatus) -> Self {
        self.with("status", status.name())
    }

    /// Only runs whose address starts with `prefix`. Set it once.
    pub fn prefix(self, prefix: impl Into<String>) -> Self {
        self.with("prefix", prefix)
    }

    /// Only runs with the label `name` of `value`. Repeat it for more, all of which a run must have.
    pub fn label(self, name: &str, value: &str) -> Self {
        self.with("label", format!("{name}={value}"))
    }

    /// Only runs that a turn of `parent` created as children. Set it once.
    pub fn parent(self, parent: &ActorAddress) -> Self {
        self.with("parent", parent.as_str())
    }

    /// Only runs that started at or after `since`, in whole milliseconds. Set it once.
    pub fn started_since(self, since: Timestamp) -> Self {
        self.with("startedSince", format_instant(since))
    }

    /// Only runs that started before `until`, in whole milliseconds. Set it once.
    pub fn started_until(self, until: Timestamp) -> Self {
        self.with("startedUntil", format_instant(until))
    }

    /// Only runs that ended at or after `since`. A page can then be short, or empty, while there is a next one. Set it
    /// once.
    pub fn ended_since(self, since: Timestamp) -> Self {
        self.with("endedSince", format_instant(since))
    }

    /// Only runs that ended before `until`. A page can then be short, or empty, while there is a next one. Set it once.
    pub fn ended_until(self, until: Timestamp) -> Self {
        self.with("endedUntil", format_instant(until))
    }

    /// Only stuck runs: those that have not ended and will not go on by themselves; [`FlowRunView::stuck`] says why,
    /// and [`ActorClient::retry_run`] moves one on. A page can then be short, or empty, while there is a next one. Not
    /// together with [`Self::ended_since`] or [`Self::ended_until`]. Set it once.
    pub fn stuck(self) -> Self {
        self.with("stuck", "true")
    }

    /// The oldest runs first.
    pub fn oldest_first(self) -> Self {
        self.with("order", "asc")
    }

    /// The runs after `cursor`, the `next` of the page before, read with the same filters and order.
    pub fn after(mut self, cursor: impl Into<String>) -> Self {
        self.cursor = Some(cursor.into());
        self
    }

    /// At most `limit` runs, 1 to 1,000; the server's default, 100, when not set.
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

/// Flow runs of any type that the server knows, by address and JSON. The server must have the flow routes
/// (`cicada_actors::flow_routes`), or each call is a [`ClientError::Api`](crate::ClientError::Api) with a `404` whose
/// problem type is `about:blank`. Code that has the flow's Rust type uses `FlowRun::start` and its `FlowHandle`
/// instead. A type that is not registered, or is no flow, is an error with the server's `404 no-such-type`.
impl ActorClient {
    /// One page of the runs of every flow (`GET /flows`), without their output. [`FlowRunPage::complete`] is false while
    /// the server still builds the list. A server that declares no `cicada_actors::FlowRuns` is an error with `404
    /// no-such-projection`; a cursor from before an upgrade that rebuilt the list is one with `409
    /// projection-version-changed`: read again from the first page.
    pub async fn list_runs(&self, query: &FlowRunsQuery) -> ClientResult<FlowRunPage> {
        self.call(Method::GET, self.url("/flows", &query.query())?, None).await?.ok()
    }

    /// Starts the run at `run` with `input` (`PUT /flows/{path}`). A run that exists is reported with `created ==
    /// false`: it goes on as it is, and this input is not used. An input that does not fit the flow's registered
    /// contract is an error with `422 invalid-state`, and nothing is created.
    pub async fn start_run(&self, run: &ActorAddress, input: Value) -> ClientResult<StartFlowRunResponse> {
        self.start_run_with(run, &StartFlowRunRequest { input, ..StartFlowRunRequest::default() }).await
    }

    /// As [`Self::start_run`], with everything a start takes: the input, and the labels to find the run by.
    ///
    /// ```no_run
    /// # async fn example(actors: cicada_client::ActorClient) -> Result<(), Box<dyn std::error::Error>> {
    /// use cicada::ActorAddress;
    /// use cicada::api::flows::StartFlowRunRequest;
    ///
    /// let request = StartFlowRunRequest {
    ///     input: serde_json::json!({"email": "ada@example.com"}),
    ///     labels: [("tenant".to_owned(), "acme".to_owned())].into(),
    /// };
    /// actors.start_run_with(&ActorAddress::parse("flows.onboarding/user-42")?, &request).await?;
    /// # Ok(()) }
    /// ```
    pub async fn start_run_with(
        &self,
        run: &ActorAddress,
        request: &StartFlowRunRequest,
    ) -> ClientResult<StartFlowRunResponse> {
        let body = encode(request)?;
        let answer = self.call(Method::PUT, self.url(&path(run, ""), &[])?, Some(body)).await?;
        match answer.status {
            StatusCode::CREATED | StatusCode::OK => answer.decode(),
            _ => Err(answer.failure()),
        }
    }

    /// The run at `run` as it is now (`GET /flows/{path}`); `None` when it does not exist.
    pub async fn get_run(&self, run: &ActorAddress) -> ClientResult<Option<FlowRunView>> {
        existing(self.call(Method::GET, self.url(&path(run, ""), &[])?, None).await?)
    }

    /// Whether a `403` of the route of one run is about that run: the server has the flow routes at this client's
    /// address, as `GET /flows/types`, which every `read` and `worker` token may ask, answers. A token check says `403`
    /// for a path without a route too. For [`ActorCalls::flow_run`](cicada::ActorCalls::flow_run) and the command line.
    #[doc(hidden)]
    pub async fn flow_routes_refuse(&self) -> bool {
        let Ok(url) = self.url("/flows/types", &[]) else { return false };
        self.call(Method::GET, url, None).await.is_ok_and(|answer| answer.status == StatusCode::OK)
    }

    /// As [`Self::get_run`], with the parts that `include` names: its input, its steps, or its steps with their
    /// results.
    ///
    /// ```no_run
    /// # async fn example(actors: cicada_client::ActorClient) -> Result<(), Box<dyn std::error::Error>> {
    /// use cicada::ActorAddress;
    /// use cicada::api::flows::FlowRunInclude;
    ///
    /// let run = ActorAddress::parse("flows.onboarding/user-42")?;
    /// if let Some(run) = actors.get_run_with(&run, &[FlowRunInclude::Steps]).await? {
    ///     for step in run.steps.unwrap_or_default() {
    ///         println!("{} {}", step.id, step.status.name());
    ///     }
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn get_run_with(
        &self,
        run: &ActorAddress,
        include: &[FlowRunInclude],
    ) -> ClientResult<Option<FlowRunView>> {
        let query: Vec<_> = include.iter().map(|part| ("include", part.name().to_owned())).collect();
        existing(self.call(Method::GET, self.url(&path(run, ""), &query)?, None).await?)
    }

    /// The run at `run` once it has ended after at least `retries` retries, or as it is after `wait`, which is at most
    /// [`MAX_FLOW_RUN_WAIT`](cicada::api::flows::MAX_FLOW_RUN_WAIT); `None` when it does not exist. Look at the status:
    /// a run that has not ended is no error, and the caller asks again. `retries` is 0, or what [`Self::retry_run`]
    /// answered, so that the failure from before the retry does not count. The request takes as long as `wait`, so a
    /// timeout of the [`reqwest::Client`] must be longer.
    pub async fn wait_run(
        &self,
        run: &ActorAddress,
        wait: Duration,
        retries: u32,
    ) -> ClientResult<Option<FlowRunView>> {
        let query = [("wait", format_duration(wait)), ("retries", retries.to_string())];
        existing(self.call(Method::GET, self.url(&path(run, ""), &query)?, None).await?)
    }

    /// Sends the run at `run` the signal `name` with `value` (`POST /flows/{path}/signals`). With an `id` of the
    /// caller's own a repeat counts once. Errors: `404 no-such-instance` without the run, `409` when it has ended,
    /// `422` for a name or a value that no run takes.
    pub async fn signal_run(
        &self,
        run: &ActorAddress,
        name: &str,
        value: Value,
        id: Option<MessageId>,
    ) -> ClientResult<SendReceipt> {
        let body = encode(&SignalFlowRunRequest { name: name.to_owned(), value, id })?;
        accepted(self.call(Method::POST, self.url(&path(run, "/signals"), &[])?, Some(body)).await?)
    }

    /// Asks the run at `run` to stop (`POST /flows/{path}/cancel`): it runs its cleanup and is then cancelled. A run
    /// that has ended keeps its end. A run that does not exist is an error with `404 no-such-instance`.
    pub async fn cancel_run(&self, run: &ActorAddress) -> ClientResult<SendReceipt> {
        accepted(self.call(Method::POST, self.url(&path(run, "/cancel"), &[])?, None).await?)
    }

    /// Runs the failed run at `run` again from where it failed, or moves the stuck run at `run` on from where it
    /// stopped (`POST /flows/{path}/retry`). Errors: `404 no-such-instance` without the run, and `409` with the reason
    /// when the run is neither failed nor stuck, or cannot be retried.
    pub async fn retry_run(&self, run: &ActorAddress) -> ClientResult<RetryFlowRunResponse> {
        let answer = self.call(Method::POST, self.url(&path(run, "/retry"), &[])?, None).await?;
        match answer.status {
            StatusCode::ACCEPTED => answer.decode(),
            _ => Err(answer.failure()),
        }
    }

    /// Asks many runs to stop, by address or by filter, at most 1000 per call (`POST /flows/bulk-cancel`), as
    /// [`Self::cancel_run`] does for one. Runs that have ended or are being cancelled are skipped, and a repeat of the
    /// call does not ask a run twice: call again while [`BulkFlowRunsResponse::more`]. After 5 seconds a call stops at
    /// the next run that it could ask, once it has asked one; runs that it skips do not stop it. A filter needs the
    /// list, as [`Self::list_runs`] does. It takes an `operator` token.
    ///
    /// A filter also skips a run whose last cancel failed and that took no turn since, so that the loop comes to an
    /// end. Once the code is mended, send the failed messages again with [`ActorClient::bulk_retry`], or name the runs
    /// with [`BulkCancelFlowRunsRequest::runs`], which always asks them.
    pub async fn bulk_cancel_runs(&self, request: &BulkCancelFlowRunsRequest) -> ClientResult<BulkFlowRunsResponse> {
        self.call(Method::POST, self.url("/flows/bulk-cancel", &[])?, Some(encode(request)?)).await?.ok()
    }

    /// Retries many failed runs, or moves many stuck ones on, by address or by filter, at most 1000 per call (`POST
    /// /flows/bulk-retry`), as [`Self::retry_run`] does for one. Runs that cannot be retried are skipped, and a repeat
    /// of the call does not retry a run twice: call again while [`BulkFlowRunsResponse::more`]. After 5 seconds a call
    /// stops at the next run that it could ask, once it has asked one; runs that it skips do not stop it. A filter
    /// needs the list, as [`Self::list_runs`] does. It takes an `operator` token.
    ///
    /// Give `ended_until` when you loop. A run that fails again is a failed run again, so without it the loop may never
    /// end while the cause is not mended. Stuck runs, and runs by address, have no such bound: mend the cause first.
    ///
    /// ```no_run
    /// # async fn example(actors: cicada_client::ActorClient, incident: cicada::time::Timestamp, looked_at: cicada::time::Timestamp) -> cicada_client::ClientResult<()> {
    /// use cicada::api::flows::BulkRetryFlowRunsRequest;
    ///
    /// let mut failed = BulkRetryFlowRunsRequest::prefix("flows.onboarding/");
    /// (failed.ended_since, failed.ended_until) = (Some(incident), Some(looked_at));
    /// while actors.bulk_retry_runs(&failed).await?.more {}
    /// # Ok(()) }
    /// ```
    pub async fn bulk_retry_runs(&self, request: &BulkRetryFlowRunsRequest) -> ClientResult<BulkFlowRunsResponse> {
        self.call(Method::POST, self.url("/flows/bulk-retry", &[])?, Some(encode(request)?)).await?.ok()
    }
}

/// The path of `run`, with `below` after it.
pub(crate) fn path(run: &ActorAddress, below: &str) -> String {
    format!("/flows/{run}{below}")
}

fn existing(answer: Answer) -> ClientResult<Option<FlowRunView>> {
    match answer.status {
        StatusCode::OK => answer.decode().map(Some),
        StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_INSTANCE),
        _ => Err(answer.failure()),
    }
}

fn accepted(answer: Answer) -> ClientResult<SendReceipt> {
    match answer.status {
        StatusCode::ACCEPTED => receipt(&answer, false),
        StatusCode::OK => receipt(&answer, true),
        _ => Err(answer.failure()),
    }
}
