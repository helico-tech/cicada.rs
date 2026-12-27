//! The container routes, `/containers` and `/containers/{type}/{key}` (ADR 0132) with the log of a job (ADR 0138)
//! and its stored files (ADR 0141): container jobs by address, for a caller without the job's type.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use cicada::ActorAddress;
use cicada::api::containers::{
    ContainerFileListView, ContainerJobStatus, ContainerLogEnd, ContainerLogFailure, ContainerLogLine,
    ContainerLogOrigin, ContainerLogPage, ContainerPage, ContainerView,
};
use cicada::api::{Problem, problem_types};
use cicada::time::{Timestamp, format_instant};
use futures_core::Stream;
use reqwest::{Method, Response, StatusCode};
use tokio::sync::mpsc;

use super::{ActorClient, ClientError, ClientResult};
use crate::changes::{ChangeStreamError, Hint, HintStream, read_stream};

/// The failures in a row that end a [`ContainerLogFollow`], the last without a wait after it.
const MAX_FAILURES: u32 = 6;

/// How long the server may take to open a file: longer than it waits for its own output store.
const FILE_WAIT: Duration = Duration::from_secs(40);

/// The longest wait for the next part of a file.
const PART_WAIT: Duration = Duration::from_secs(45);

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

/// Where a read of a container job's log starts, and how many lines it gives: from the first line on, until set
/// otherwise.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainerLogQuery {
    cursor: Option<String>,
    tail: Option<u32>,
    limit: Option<u32>,
}

impl ContainerLogQuery {
    /// The log from its first line.
    pub fn new() -> Self {
        Self::default()
    }

    /// The lines after `position`: the `next` or `position` of a page, or the `position` of a line, also when another
    /// node gave it. Not with [`tail`](Self::tail).
    pub fn after(mut self, position: impl Into<String>) -> Self {
        self.cursor = Some(position.into());
        self
    }

    /// Starts `lines` lines before the end, 1 to 1,000. Not with [`after`](Self::after) or [`limit`](Self::limit).
    pub fn tail(mut self, lines: u32) -> Self {
        self.tail = Some(lines);
        self
    }

    /// At most `limit` lines in a page, 1 to 1,000; 1,000 when not set. [`ActorClient::follow_container_log`] has no
    /// pages and leaves it out.
    pub fn limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit);
        self
    }

    fn query(&self) -> Vec<(&'static str, String)> {
        let number = |name, number: Option<u32>| number.map(|number| (name, number.to_string()));
        let cursor = self.cursor.clone().map(|cursor| ("cursor", cursor));
        cursor.into_iter().chain(number("tail", self.tail)).chain(number("limit", self.limit)).collect()
    }
}

/// What [`ActorClient::follow_container_log`] gives.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContainerLogEvent {
    /// Where the lines after this come from: first on each connection, and again when it changes.
    Source(ContainerLogOrigin),
    /// The next line.
    Line(ContainerLogLine),
    /// The job has ended and every line was given: the last item.
    End(ContainerLogEnd),
}

/// An event of the stream, as the node sends it.
enum LogEvent {
    Given(ContainerLogEvent),
    Failed(ContainerLogFailure),
}

impl Hint for LogEvent {
    /// A line of a log is at most 16 KiB, and JSON writes a control character in six bytes.
    const LIMIT: usize = 256 * 1024;
    const LONG_LINE: &'static str = "line exceeds 256 KiB";
    const LONG_DATA: &'static str = "event data exceeds 256 KiB";

    fn read(kind: &[u8], data: &[u8]) -> Result<Option<Self>, ChangeStreamError> {
        let event = match kind {
            b"source" => serde_json::from_slice(data).map(|origin| Self::Given(ContainerLogEvent::Source(origin))),
            b"line" => serde_json::from_slice(data).map(|line| Self::Given(ContainerLogEvent::Line(line))),
            b"end" => serde_json::from_slice(data).map(|end| Self::Given(ContainerLogEvent::End(end))),
            b"failed" => serde_json::from_slice(data).map(Self::Failed),
            _ => return Ok(None),
        };
        event.map(Some).map_err(|_| ChangeStreamError::Malformed("an event of the log has invalid data"))
    }
}

/// A boxed, `Unpin` and `Send` stream of the log of a container job, from
/// [`follow_container_log`](ActorClient::follow_container_log). It ends after a
/// [`ContainerLogEvent::End`] or an error.
pub type ContainerLogFollow = Pin<Box<dyn Stream<Item = ClientResult<ContainerLogEvent>> + Send>>;

/// The reading side of a [`Follower`], which ends when this is dropped.
struct Follow(mpsc::Receiver<ClientResult<ContainerLogEvent>>);

impl Stream for Follow {
    type Item = ClientResult<ContainerLogEvent>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

/// Reads the log of `job` over as many connections as it takes.
struct Follower {
    client: ActorClient,
    job: ActorAddress,
    /// Where the next connection starts: after the last line with a position, or where the node said that the log goes
    /// on before there was one.
    query: ContainerLogQuery,
    /// The lines given without a position, those of the tail in the job's end: the next connection gives them again.
    tail_lines: usize,
    failures: u32,
}

impl Follower {
    async fn open(&self) -> ClientResult<HintStream<LogEvent>> {
        let url = self.client.url(&format!("/containers/{}/log/stream", self.job), &self.query.query())?;
        Ok(read_stream(self.client.open_events(url).await?))
    }

    async fn run(mut self, mut events: HintStream<LogEvent>, given: mpsc::Sender<ClientResult<ContainerLogEvent>>) {
        loop {
            let Err(failure) = self.read(events, &given).await else { return };
            events = match self.again(failure).await {
                Ok(events) => events,
                Err(error) => {
                    let _ = given.send(Err(error)).await;
                    return;
                }
            };
        }
    }

    /// Gives the events of one connection. `Ok` at the end of the log, and when nobody reads on.
    async fn read(
        &mut self,
        mut events: HintStream<LogEvent>,
        given: &mpsc::Sender<ClientResult<ContainerLogEvent>>,
    ) -> ClientResult<()> {
        let (failures, mut seen, mut gave) = (self.failures, 0, false);
        while let Some(event) = std::future::poll_fn(|cx| events.as_mut().poll_next(cx)).await {
            let event = match event.map_err(|e| ClientError::Body(format!("the log of {}: {e}", self.job)))? {
                LogEvent::Given(event) => event,
                LogEvent::Failed(ContainerLogFailure { message }) => {
                    // A node that answers and cannot read is no better than one that does not answer.
                    if !gave {
                        self.failures = failures;
                    }
                    return Err(ClientError::Api(Problem {
                        problem_type: "about:blank".to_owned(),
                        title: "The node could not read the log".to_owned(),
                        status: StatusCode::SERVICE_UNAVAILABLE.as_u16(),
                        detail: Some(message),
                        instance: None,
                    }));
                }
            };
            self.failures = 0;
            if let ContainerLogEvent::Source(ContainerLogOrigin { position: Some(position), .. }) = &event {
                self.query = ContainerLogQuery::new().after(position);
            }
            if let ContainerLogEvent::Line(line) = &event {
                match &line.position {
                    Some(position) => self.query = ContainerLogQuery::new().after(position),
                    None => {
                        seen += 1;
                        if seen <= self.tail_lines {
                            continue;
                        }
                        self.tail_lines = seen;
                    }
                }
                gave = true;
            }
            let ended = matches!(event, ContainerLogEvent::End(_));
            if given.send(Ok(event)).await.is_err() || ended {
                return Ok(());
            }
        }
        Err(ClientError::Body(format!("the stream of the log of {} ended before the log did", self.job)))
    }

    /// Connects again after a wait, for as long as a later try may help.
    async fn again(&mut self, mut failure: ClientError) -> ClientResult<HintStream<LogEvent>> {
        loop {
            self.failures += 1;
            if self.failures >= MAX_FAILURES {
                return Err(failure);
            }
            tokio::time::sleep(Duration::from_secs(1 << (self.failures - 1))).await;
            match self.open().await {
                Ok(events) => return Ok(events),
                Err(error) if error.status().is_some_and(|status| status < 500) => return Err(error),
                Err(error) => failure = error,
            }
        }
    }
}

/// A stored file of a container job that is being downloaded, from
/// [`download_container_file`](ActorClient::download_container_file).
#[derive(Debug)]
pub struct ContainerFile {
    response: Response,
    /// What it is, for an error.
    what: String,
}

impl ContainerFile {
    /// Its size in bytes, as the server says; `None` when a proxy left that out.
    pub fn size(&self) -> Option<u64> {
        self.response.content_length()
    }

    /// The next part of its contents, `None` after the last one. A file that is cut off, as when the server's output
    /// store fails on the way, and one of which nothing comes for 45 seconds, is an error: what was read before is then
    /// not the whole file.
    pub async fn chunk(&mut self) -> ClientResult<Option<Vec<u8>>> {
        let part = tokio::time::timeout(PART_WAIT, self.response.chunk()).await;
        let late = |_| ClientError::Body(format!("{}: nothing came for {} s", self.what, PART_WAIT.as_secs()));
        let part = part.map_err(late)?.map_err(|error| ClientError::Http(error.without_url()))?;
        Ok(part.map(Vec::from))
    }

    /// The rest of its contents, whole in memory.
    pub async fn bytes(mut self) -> ClientResult<Vec<u8>> {
        let mut contents = Vec::new();
        while let Some(part) = self.chunk().await? {
            contents.extend(part);
        }
        Ok(contents)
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

    /// One page of the log of `job` (`GET /containers/{path}/log`), oldest line first; `None` when there is no such job
    /// and nothing is stored of its log. The page says where its lines come from: the container, the output store, or
    /// the tail kept in the job's end. A failing store or container runtime of the server is an error with `503`.
    ///
    /// ```no_run
    /// # async fn example(
    /// #     actors: cicada_client::ActorClient,
    /// #     job: cicada::ActorAddress,
    /// # ) -> cicada_client::ClientResult<()> {
    /// use cicada_client::ContainerLogQuery;
    ///
    /// let mut query = ContainerLogQuery::new();
    /// while let Some(page) = actors.read_container_log(&job, &query).await? {
    ///     page.items.iter().for_each(|line| println!("{}", line.text));
    ///     let Some(next) = page.next else { break };
    ///     query = ContainerLogQuery::new().after(next);
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn read_container_log(
        &self,
        job: &ActorAddress,
        query: &ContainerLogQuery,
    ) -> ClientResult<Option<ContainerLogPage>> {
        let url = self.url(&format!("/containers/{job}/log"), &query.query())?;
        let answer = self.call(Method::GET, url, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_INSTANCE),
            _ => Err(answer.failure()),
        }
    }

    /// Follows the log of `job` (`GET /containers/{path}/log/stream`): the lines from where `query` starts, then each
    /// new one until the job has ended, which the last item says; `None` when there is no such job and nothing is
    /// stored of its log.
    ///
    /// A connection that is lost, or whose server stops, is opened again after the last line, so no line is lost or
    /// comes twice, also when another node answers. Only a line that Docker stamped more than a second before the lines
    /// around it is missed then. After a `tail`, and where the stored lines end, a line stamped in an earlier second
    /// than the first line read there is missed too, also without a new connection. After a failure it waits 1, 2, 4, 8
    /// and 16 seconds; the sixth in a row is the last item. The stream reads ahead of its caller by a few lines.
    ///
    /// ```no_run
    /// # async fn example(
    /// #     actors: cicada_client::ActorClient,
    /// #     job: cicada::ActorAddress,
    /// # ) -> cicada_client::ClientResult<()> {
    /// use cicada_client::{ContainerLogEvent, ContainerLogQuery};
    /// use futures::StreamExt;
    ///
    /// let Some(mut log) = actors.follow_container_log(&job, &ContainerLogQuery::new().tail(10)).await? else {
    ///     return Ok(());
    /// };
    /// while let Some(event) = log.next().await {
    ///     match event? {
    ///         ContainerLogEvent::Line(line) => println!("{}", line.text),
    ///         ContainerLogEvent::End(end) => println!("ended: {:?}", end.status),
    ///         _ => {}
    ///     }
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn follow_container_log(
        &self,
        job: &ActorAddress,
        query: &ContainerLogQuery,
    ) -> ClientResult<Option<ContainerLogFollow>> {
        let query = ContainerLogQuery { limit: None, ..query.clone() };
        let follower = Follower { client: self.clone(), job: job.clone(), query, tail_lines: 0, failures: 0 };
        let events = match follower.open().await {
            Ok(events) => events,
            Err(ClientError::Api(problem)) if problem.problem_type == problem_types::NO_SUCH_INSTANCE => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let (given, received) = mpsc::channel(16);
        tokio::spawn(async move {
            let gone = given.clone();
            tokio::select! {
                () = gone.closed() => {}
                () = follower.run(events, given) => {}
            }
        });
        Ok(Some(Box::pin(Follow(received))))
    }

    /// The files that `job` left in the output store of the server (`GET /containers/{path}/files`), by path; `None`
    /// when there is no such job and nothing is stored of it. They are stored at the end of the job:
    /// [`ContainerFileListView::complete`] is false before it.
    pub async fn list_container_files(&self, job: &ActorAddress) -> ClientResult<Option<ContainerFileListView>> {
        let answer = self.call(Method::GET, self.url(&format!("/containers/{job}/files"), &[])?, None).await?;
        match answer.status {
            StatusCode::OK => answer.decode().map(Some),
            StatusCode::NOT_FOUND => answer.absent(problem_types::NO_SUCH_INSTANCE),
            _ => Err(answer.failure()),
        }
    }

    /// Opens the stored file of `job` at `path`, one of [`Self::list_container_files`], to read it part by part
    /// (`GET /containers/{path}/files/content`); `None` when the server has no such file or job. The timeout of the
    /// client does not count for the contents, so a large file may take its time.
    ///
    /// ```no_run
    /// # async fn example(
    /// #     actors: cicada_client::ActorClient,
    /// #     job: cicada::ActorAddress,
    /// # ) -> Result<(), Box<dyn std::error::Error>> {
    /// use std::io::Write;
    ///
    /// let Some(mut report) = actors.download_container_file(&job, "/out/report.html").await? else { return Ok(()) };
    /// let mut saved = std::fs::File::create("report.html")?;
    /// while let Some(part) = report.chunk().await? {
    ///     saved.write_all(&part)?;
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn download_container_file(&self, job: &ActorAddress, path: &str) -> ClientResult<Option<ContainerFile>> {
        let url = self.url(&format!("/containers/{job}/files/content"), &[("path", path.to_owned())])?;
        let absent = [problem_types::NO_SUCH_INSTANCE, problem_types::NO_SUCH_FILE];
        match self.open(url, FILE_WAIT).await {
            Ok(response) => Ok(Some(ContainerFile { response, what: format!("the file {path} of {job}") })),
            Err(ClientError::Api(problem)) if absent.contains(&problem.problem_type.as_str()) => Ok(None),
            Err(error) => Err(error),
        }
    }
}
