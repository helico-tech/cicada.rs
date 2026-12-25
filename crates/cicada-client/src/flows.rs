//! The flow routes, `/flows/{type}/{key}` (ADR 0122): runs by address and JSON, for a caller without the flow's type.

use std::time::Duration;

use cicada::ActorAddress;
use cicada::api::flows::{
    FlowRunView, RetryFlowRunResponse, SignalFlowRunRequest, StartFlowRunRequest, StartFlowRunResponse,
};
use cicada::api::problem_types;
use cicada::store::MessageId;
use cicada::time::format_duration;
use reqwest::{Method, StatusCode};
use serde_json::Value;

use super::{ActorClient, Answer, ClientResult, encode, receipt};
use crate::SendReceipt;

/// Flow runs of any type that the server knows, by address and JSON. The server must have the flow routes
/// (`cicada_actors::flow_routes`), or each call is a [`ClientError::Api`](crate::ClientError::Api) with a `404` whose
/// problem type is `about:blank`. Code that has the flow's Rust type uses `FlowRun::start` and its `FlowHandle`
/// instead. A type that is not registered, or is no flow, is an error with the server's `404 no-such-type`.
impl ActorClient {
    /// Starts the run at `run` with `input` (`PUT /flows/{path}`). A run that exists is reported with `created ==
    /// false`: it goes on as it is, and this input is not used. An input that does not fit the flow's registered
    /// contract is an error with `422 invalid-state`, and nothing is created.
    pub async fn start_run(&self, run: &ActorAddress, input: Value) -> ClientResult<StartFlowRunResponse> {
        let body = encode(&StartFlowRunRequest { input })?;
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

    /// Runs the failed run at `run` again from where it failed (`POST /flows/{path}/retry`). Errors: `404
    /// no-such-instance` without the run, and `409` with the reason when it has not failed or cannot be retried.
    pub async fn retry_run(&self, run: &ActorAddress) -> ClientResult<RetryFlowRunResponse> {
        let answer = self.call(Method::POST, self.url(&path(run, "/retry"), &[])?, None).await?;
        match answer.status {
            StatusCode::ACCEPTED => answer.decode(),
            _ => Err(answer.failure()),
        }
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
