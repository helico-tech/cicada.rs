//! The reading of a container job's log from two places in one order: its running container and the output store.
//! [`LogReader`] serves the routes of the log here (ADR 0138) and the transcript of `cicada-agents` (ADR 0103). Public
//! for that crate only, and no part of the API.

use std::collections::VecDeque;
use std::fmt::{self, Display};
use std::future::{Future, poll_fn};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use cicada::OpError;
use cicada::api::containers::ContainerLogSource;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::logs::{Behind, Counter};
use crate::{
    ContainerError, ContainerRuntime, ContainerStatus, ErrorKind, Label, LineRule, LogCursor, LogEnd, LogFollow,
    LogLine, OutputError, OutputErrorKind, OutputStore, PREFIX_LABEL, StoredLine,
};

/// The most containers' logs that readers sharing one [`LogPlaces::follows`] follow at once. A reader past them asks
/// the runtime for new lines at each interval.
pub const MAX_FOLLOWS: usize = 32;

/// The lines a reader reads at once.
const PAGE_LINES: u32 = 1000;
/// The most lines before its cursor that a page of a container reads again, to know the seconds they are stamped in.
const REREAD: u64 = 500;
/// The largest number in a position: JavaScript reads it whole, and sums of a few stay far from the end of a `u64`.
const MAX_NUMBER: u64 = 1 << 53;
/// How long the runtime may take to say whether it has a container.
pub(crate) const WAIT: Duration = Duration::from_secs(2);
/// How long the runtime and the store may take for one read of a log.
const READ_WAIT: Duration = Duration::from_secs(30);
/// The wait after the first error in a row; it doubles with each further one.
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
/// The longest wait after errors.
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// The errors in a row that end a stream: the sixth is its last item.
pub const MAX_ERRORS: u32 = 6;

/// A place in a job's log, after a line: opaque on the wire. `5.100:2` has the number that the next line has in the
/// output store, and a cursor of the runtime. A read of the container goes on from the cursor, and a read of the store
/// from the number: it drops nothing by the cursor, which also counts lines of its second from before that number.
///
/// Either can be missing. A line in the middle of the store has no cursor: `5.`. The tail of a running container has no
/// number: `.100:2`. The store then looks for the line by its second and count. Where the store drops lines, the count
/// of the kept ones differs, and comes first: `~100:1.100:2`.
///
/// `5-95.100:2` is on the way to line 100: a node whose store does not have the lines before it reads them again from
/// the container, a part in each request, and drops them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    number: Option<u64>,
    /// The lines after this place that are still to drop; only with a number and a cursor.
    skip: u64,
    /// The place among the lines that the store keeps; only looked at without a number.
    kept: LogCursor,
    cursor: Option<LogCursor>,
}

impl Position {
    /// Before the first line.
    pub const START: Self = Self { number: Some(0), skip: 0, kept: LogCursor::START, cursor: None };
}

impl Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.number {
            Some(number) => write!(f, "{number}")?,
            None if Some(self.kept) != self.cursor => write!(f, "~{}", self.kept)?,
            None => {}
        }
        if self.skip > 0 {
            write!(f, "-{}", self.skip)?;
        }
        f.write_str(".")?;
        self.cursor.map_or(Ok(()), |cursor| cursor.fmt(f))
    }
}

/// A text that is no [`Position`].
#[derive(Debug, PartialEq, Eq)]
pub struct NoPosition;

impl FromStr for Position {
    type Err = NoPosition;

    fn from_str(text: &str) -> Result<Self, NoPosition> {
        // Docker takes a second of 32 bits.
        let fits = |cursor: &LogCursor| {
            !cursor.is_new_start() && cursor.second() <= i32::MAX.into() && cursor.skipped() <= MAX_NUMBER
        };
        let cursor = |text: &str| text.parse().ok().filter(fits).ok_or(NoPosition);
        let count = |text: &str| text.parse().ok().filter(|count| *count <= MAX_NUMBER).ok_or(NoPosition);
        let (number, runtime) = text.split_once('.').ok_or(NoPosition)?;
        let runtime = if runtime.is_empty() { None } else { Some(cursor(runtime)?) };
        let start = Self { cursor: runtime, ..Self::START };
        let place = match (number, runtime) {
            ("", Some(at)) => Self { number: None, kept: at, ..start },
            (kept, Some(_)) if kept.starts_with('~') => Self { number: None, kept: cursor(&kept[1..])?, ..start },
            (number, _) => match (number.split_once('-'), runtime) {
                (Some((number, skip)), Some(_)) => Self { number: Some(count(number)?), skip: count(skip)?, ..start },
                _ => Self { number: Some(count(number)?), ..start },
            },
        };
        if place.to_string() == text { Ok(place) } else { Err(NoPosition) } // one spelling per position
    }
}

/// Where a reader looks for logs.
#[derive(Clone)]
pub struct LogPlaces {
    /// This node's container runtime; none for a node that reads the store alone.
    pub runtime: Option<Arc<dyn ContainerRuntime>>,
    /// The output store of the job.
    pub store: Option<Arc<dyn OutputStore>>,
    /// The time between two looks for new lines, where no follow gives them.
    pub interval: Duration,
    /// The places of the follows, [`MAX_FOLLOWS`] of them.
    pub follows: Arc<Semaphore>,
}

/// What is known of a job when its log is read.
#[derive(Clone, Debug, Default)]
pub struct JobLog {
    /// The container's name and its prefix; none for a job that has no container yet, or whose key names none.
    pub name: Option<(String, String)>,
    /// Whether the runtime can have its container.
    pub in_runtime: bool,
    /// Whether the store can have its log.
    pub in_store: bool,
    /// Whether the runtime has to say if it has the container, so that its failure is one of the read. Otherwise the
    /// reader goes on with the store, as on a node that has no container runtime.
    pub must_answer: bool,
    /// Whether no container was made yet: every line of the log is still to come.
    pub unstarted: bool,
    /// Whether the job has ended.
    pub ended: bool,
    /// What its end says about its log in the store.
    pub stored: Stored,
    /// Whether it ended as the runtime failed too often, so that its container may still run.
    pub given_up: bool,
    /// The tail kept in its end.
    pub tail: String,
}

/// What the end of a job says about its log in the store.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stored {
    /// Nothing is known to be missing.
    #[default]
    Whole,
    /// The actor stored nothing itself: what is there is as far as an archiver came.
    Unknown,
    /// Lines are missing, as the container was gone or the store failed before the last was stored.
    Part,
}

/// What a look at a job found.
pub enum Look {
    /// Read its log so.
    Read(JobLog),
    /// Nothing to read yet: look again after the interval.
    Wait,
    /// Nothing more to read: the stream ends without an [`LogEvent::End`].
    Stop,
}

/// The job whose log is streamed.
pub trait LogJob: Send {
    /// Reads where the job is now.
    fn look(&mut self) -> impl Future<Output = Result<Look, LogError>> + Send;
}

/// Why a log cannot be read.
#[derive(Debug)]
pub enum LogError {
    /// The output store failed.
    Outputs(OutputError),
    /// The container runtime failed.
    Runtime(ContainerError),
    /// The follow of the container's log broke.
    Follow(ContainerError),
    /// The actors' store failed.
    Actors(OpError),
    /// The state of the job does not read.
    Job(String),
}

impl LogError {
    /// Whether a later try may cure it.
    fn is_retryable(&self) -> bool {
        match self {
            Self::Outputs(e) => e.kind == OutputErrorKind::Unavailable,
            Self::Runtime(e) => e.kind == ErrorKind::DaemonUnavailable,
            Self::Follow(_) => true,
            Self::Actors(e) => matches!(e, OpError::Store(e) if e.is_unavailable()),
            Self::Job(_) => false,
        }
    }
}

impl Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Outputs(e) => write!(f, "the output store: {e}"),
            Self::Runtime(e) => write!(f, "the container runtime: {e}"),
            Self::Follow(e) => write!(f, "the follow of the container's log: {e}"),
            Self::Actors(e) => write!(f, "the actors' store: {e}"),
            Self::Job(why) => write!(f, "the job: {why}"),
        }
    }
}

/// A line that a reader gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadLine {
    /// The line; without a stream and a time from the tail of the job's end.
    pub text: ReadText,
    /// Where to go on after it; none for a line of the tail of the job's end.
    pub position: Option<Position>,
    /// Whether it came from the container, and not from what is kept of its log.
    pub live: bool,
}

/// The text of a [`ReadLine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadText {
    /// A line of the log.
    Line(LogLine),
    /// A line of the tail kept in the job's end.
    Kept(String),
}

/// One read of a log.
#[derive(Debug)]
pub struct Batch {
    /// Where the lines come from.
    pub source: ContainerLogSource,
    /// The lines, oldest first.
    pub lines: Vec<ReadLine>,
    /// Whether there may be more to read now.
    pub more: bool,
    /// Whether the job has ended and no line will follow, once there is no more.
    pub ended: bool,
    /// Whether lines can be missing after the last one.
    pub cut: bool,
    /// Whether this reader goes on with a follow of the container.
    follow: bool,
}

/// What a stream gives.
#[derive(Debug)]
pub enum LogEvent {
    /// Where the lines after this come from: first, and again when it changes.
    Source {
        /// The source.
        source: ContainerLogSource,
        /// Where the log goes on when no line follows at once: a reader that is cut off before its first line then goes
        /// on from there, and gets each line that comes meanwhile.
        position: Option<Position>,
    },
    /// The next line.
    Line(ReadLine),
    /// The job has ended and every line was given, but for those that can be missing.
    End {
        /// Whether lines can be missing after the last one.
        cut: bool,
    },
}

/// Where a stream is.
enum State {
    /// Look at the job and read.
    Look,
    /// Wait, then look.
    Wait(Duration),
    /// Give the lines of a follow of the container `name`.
    Follow { name: String, follow: LogFollow, gave: bool },
    /// It has ended.
    Done,
}

/// A reader of one job's log: page by page with [`read`](Self::read), or as a stream with [`next`](Self::next).
pub struct LogReader {
    places: LogPlaces,
    position: Position,
    /// Start this many lines before the end, once there is a log.
    tail: Option<u32>,
    /// The place in the container, whose cursor the position has.
    behind: Behind,
    /// The rule by which the store drops lines.
    rule: Option<LineRule>,
    /// How far the store was searched for a position without a number.
    search: Option<Search>,
    /// The runtime cannot page this log.
    blind: bool,
    /// The last follow gave the whole log: the container ended, and so did the follow, without an error.
    whole: bool,
    /// The runtime cannot follow this log.
    no_follow: bool,
    /// Whether it follows at all.
    streams: bool,
    /// The reader's place among the follows, while it follows.
    permit: Option<OwnedSemaphorePermit>,
    /// The failures since the last line, or the last poll that worked.
    errors: u32,
    source: Option<ContainerLogSource>,
    /// Whether the source was given without a position, as the tail waited for a log.
    waits: bool,
    ready: VecDeque<LogEvent>,
    state: State,
}

/// A search in the store for the line after the place `kept`.
struct Search {
    kept: LogCursor,
    /// The lines so far that `kept` counts.
    seen: u64,
    /// The number of the next line to look at.
    number: u64,
}

impl LogReader {
    /// A reader from `position` on.
    pub fn new(places: LogPlaces, position: Position) -> Self {
        let rule = places.store.as_ref().and_then(|store| store.keeps());
        Self {
            places,
            position,
            tail: None,
            behind: Behind::new(LogCursor::START),
            rule,
            search: None,
            blind: false,
            whole: false,
            no_follow: false,
            streams: false,
            permit: None,
            errors: 0,
            source: None,
            waits: false,
            ready: VecDeque::new(),
            state: State::Look,
        }
    }

    /// A reader of the last `lines` lines, and of those after them.
    pub fn tail(places: LogPlaces, lines: u32) -> Self {
        Self { tail: Some(lines), ..Self::new(places, Position::START) }
    }

    /// Where the log goes on after what was read; `None` while the last lines wait for a log to be the last of.
    pub fn position(&self) -> Option<Position> {
        let at = self.position;
        let start = at.number == Some(0) && at.skip == 0 && at.cursor == Some(LogCursor::START);
        self.tail.is_none().then_some(if start { Position::START } else { at })
    }

    /// The next event of the log of `job`, which waits for new lines until the job has ended; its last item is an
    /// [`End`](LogEvent::End) or an error. An error that a later try may cure is tried again five times, with a longer
    /// wait each time.
    pub async fn next(&mut self, job: &mut impl LogJob) -> Option<Result<LogEvent, LogError>> {
        self.streams = true;
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Some(Ok(event));
            }
            let result = match std::mem::replace(&mut self.state, State::Done) {
                State::Done => return None,
                State::Wait(wait) => {
                    tokio::time::sleep(wait).await;
                    self.state = State::Look;
                    Ok(())
                }
                State::Look => self.look(job).await,
                State::Follow { name, follow, gave } => self.follow(name, follow, gave).await,
            };
            if let Err(error) = result {
                self.errors += 1;
                if !error.is_retryable() || self.errors >= MAX_ERRORS {
                    self.state = State::Done;
                    self.permit = None;
                    return Some(Err(error));
                }
                self.state = State::Wait(backoff(self.errors));
            }
        }
    }

    /// Looks at the job, reads once, and chooses how to go on.
    async fn look(&mut self, job: &mut impl LogJob) -> Result<(), LogError> {
        let at = match job.look().await? {
            Look::Read(at) => at,
            Look::Wait => {
                self.state = State::Wait(self.places.interval);
                return Ok(());
            }
            Look::Stop => {
                self.permit = None;
                return Ok(());
            }
        };
        let batch = self.read(&at, PAGE_LINES).await?;
        let position = self.position().filter(|_| batch.lines.is_empty() && !batch.ended);
        if self.source != Some(batch.source) || self.waits && position.is_some() {
            (self.source, self.waits) = (Some(batch.source), position.is_none() && batch.lines.is_empty());
            self.ready.push_back(LogEvent::Source { source: batch.source, position });
        }
        // What only comes before a follow does not end a series of failures: the follow has still to work.
        if !batch.lines.is_empty() || !batch.follow {
            self.errors = 0;
        }
        self.ready.extend(batch.lines.into_iter().map(LogEvent::Line));
        self.state = match at.name {
            _ if batch.more => State::Look,
            _ if batch.ended => {
                self.permit = None;
                self.ready.push_back(LogEvent::End { cut: batch.cut });
                State::Done
            }
            Some((name, _)) if batch.follow => return self.open(name).await,
            _ => State::Wait(self.places.interval),
        };
        Ok(())
    }

    /// Opens a follow of the container `name` from the position on.
    async fn open(&mut self, name: String) -> Result<(), LogError> {
        // The read that chose the follow found the container in this runtime.
        let Some(runtime) = self.places.runtime.clone() else {
            self.state = State::Look;
            return Ok(());
        };
        let follow = runtime.follow_logs(&name, self.runtime_cursor()).await;
        self.state = match follow {
            Ok(follow) => {
                self.whole = false;
                State::Follow { name, follow, gave: false }
            }
            // Removed since the read.
            Err(e) if e.kind == ErrorKind::Conflict => State::Wait(self.places.interval),
            Err(e) if e.kind == ErrorKind::Unsupported => self.unsupported(),
            Err(e) => return Err(LogError::Runtime(e)),
        };
        Ok(())
    }

    /// Gives the next line of the follow; after its end, looks again.
    async fn follow(&mut self, name: String, mut follow: LogFollow, gave: bool) -> Result<(), LogError> {
        self.state = match poll_fn(|cx| follow.as_mut().poll_next(cx)).await {
            Some(Ok(followed)) => {
                self.errors = 0;
                self.behind.push(&followed.line, followed.next);
                let line = self.live(followed.line);
                self.ready.extend(line.map(LogEvent::Line));
                State::Follow { name, follow, gave: true }
            }
            Some(Err(e)) if e.kind == ErrorKind::Unsupported => self.unsupported(),
            // A lost follow: after the wait, look again, from the last cursor.
            Some(Err(e)) => return Err(LogError::Follow(e)),
            None => {
                let status = match &self.places.runtime {
                    Some(runtime) => runtime.inspect(&name).await.ok(),
                    None => None,
                };
                self.whole = matches!(status, Some(ContainerStatus::Exited { .. } | ContainerStatus::Failed { .. }));
                // One that gave nothing waits before the next, so a runtime that ends follows at once costs no loop.
                if gave && !self.whole { State::Look } else { State::Wait(self.places.interval) }
            }
        };
        Ok(())
    }

    /// The runtime cannot follow this container's log: page it.
    fn unsupported(&mut self) -> State {
        self.no_follow = true;
        self.permit = None;
        State::Look
    }

    /// Reads up to `max` lines, 1 to 1000, of the job of `at`: from its container when this node has it, and else from
    /// the store or the tail of its end. A read can give fewer lines while there are [`more`](Batch::more).
    pub async fn read(&mut self, at: &JobLog, max: u32) -> Result<Batch, LogError> {
        let mut gone = true;
        let runtime = self.places.runtime.clone().filter(|_| at.in_runtime && !self.blind);
        if let (Some(runtime), Some((name, prefix))) = (runtime, &at.name) {
            match has_container(&*runtime, name, prefix).await {
                Ok(true) => match self.read_container(&*runtime, at, name, max).await {
                    Err(LogError::Runtime(e)) if e.kind == ErrorKind::Unsupported => {
                        (self.blind, gone) = (true, false);
                    }
                    // Removed since the look.
                    Err(LogError::Runtime(e)) if e.kind == ErrorKind::Conflict => {}
                    read => return read,
                },
                Ok(false) => {}
                // What is stored comes first, as before a follow that fails.
                Err(e) if at.must_answer => {
                    self.permit = None;
                    let batch = self.read_store(at, max, false).await?;
                    return if batch.lines.is_empty() {
                        Err(LogError::Runtime(e))
                    } else {
                        Ok(Batch { more: true, ..batch })
                    };
                }
                Err(e) => {
                    unanswered(name, &e);
                    gone = false;
                }
            }
        }
        self.permit = None;
        self.read_store(at, max, gone).await
    }

    /// Reads the log of a container that this node has: the stored lines first, and then the container from the store's
    /// cursor, so no line falls between the two.
    async fn read_container(
        &mut self,
        runtime: &dyn ContainerRuntime,
        at: &JobLog,
        name: &str,
        max: u32,
    ) -> Result<Batch, LogError> {
        let runs = at.given_up && matches!(runtime.inspect(name).await, Ok(ContainerStatus::Running));
        let ended = at.ended && !runs;
        let source = ContainerLogSource::Container;
        let mut batch = Batch { source, lines: Vec::new(), more: false, ended, cut: false, follow: false };
        if let Some(lines) = self.tail {
            batch.lines = self.tail_of_container(runtime, name, lines).await?;
            self.tail = None;
            batch.follow = !ended && self.may_follow();
            return Ok(batch);
        }
        if let (Some(number), None) = (self.position.number, self.position.cursor) {
            let store = self.places.store.clone().filter(|_| at.in_store);
            let end = match &store {
                Some(store) => log_end(&**store, name).await?,
                None => LogEnd::default(),
            };
            if let Some(store) = store.filter(|_| number < end.lines) {
                let left = u32::try_from(end.lines - number).unwrap_or(max);
                batch.lines = self.stored(read_logs(&*store, name, number, max.min(left)).await?, &end);
                if !batch.lines.is_empty() {
                    batch.more = true;
                    return Ok(batch);
                }
            }
            // A store without these lines: the container gives them again, and the reader drops them.
            let cursor = Some(end.read_from().unwrap_or(LogCursor::START));
            let skip = number.saturating_sub(end.lines);
            self.position = Position { number: Some(end.lines), skip, cursor, ..self.position };
        }
        let from = self.position.cursor.unwrap_or(LogCursor::START);
        if self.behind.cursor() != from {
            self.behind = Behind::new(from);
        }
        batch.follow = !ended && self.may_follow();
        if batch.follow {
            return Ok(batch);
        }
        // The lines that the cursor skips are read again too, as only their seconds tell the place after each new line;
        // when they are many, only the last of them.
        let all = from.skipped() <= REREAD;
        let again = if all { from.skipped() } else { 1 };
        let start = LogCursor::of(from.second(), from.skipped() - again);
        let wanted = again + self.position.skip + u64::from(max);
        let wanted = u32::try_from(wanted).unwrap_or(PAGE_LINES).min(PAGE_LINES);
        let page = runtime.logs_since(name, Some(start).filter(|start| *start != LogCursor::START), wanted);
        let page = in_time(page, late_runtime).await.map_err(LogError::Runtime)?;
        let count = page.lines.len();
        batch.more = count == wanted as usize;
        if all {
            let (mut counter, mut behind) = (Counter::new(Some(start)), Behind::new(start));
            for (line, read) in page.lines.into_iter().zip(1..) {
                let Some(next) = counter.push(&line) else { continue };
                behind.push(&line, next);
                if read > again {
                    self.behind = behind;
                    batch.lines.extend(self.live(line));
                }
            }
        } else {
            let later = later_place(runtime, name, start, &page.lines).await?;
            for (line, read) in page.lines.into_iter().zip(1..).skip(1) {
                let next = later.filter(|_| read == count).unwrap_or(self.behind.cursor().counting(&line));
                self.behind = Behind::new(next);
                batch.lines.extend(self.live(line));
            }
        }
        Ok(batch)
    }

    /// The last `lines` lines of the container `name`. Their number in the store is not known: the position gets the
    /// count of the kept lines from the earliest second of them on instead.
    async fn tail_of_container(
        &mut self,
        runtime: &dyn ContainerRuntime,
        name: &str,
        lines: u32,
    ) -> Result<Vec<ReadLine>, LogError> {
        let lines = in_time(runtime.logs_tail(name, lines), late_runtime).await.map_err(LogError::Runtime)?;
        // The first line of that second: its cursor counts the lines of the tail before it, and those before the tail.
        let Some((at, first)) = lines.iter().enumerate().min_by_key(|(_, followed)| followed.next.second()) else {
            return Ok(Vec::new());
        };
        let second = first.next.second();
        let before = first.next.skipped().saturating_sub(at as u64 + 1);
        let mut kept = before;
        if let Some(keeps) = self.rule.clone() {
            let (mut next, mut left) = (LogCursor::of(second, 0), before);
            kept = 0;
            while left > 0 {
                let max = u32::try_from(left).unwrap_or(PAGE_LINES).min(PAGE_LINES);
                let page = in_time(runtime.logs_since(name, Some(next), max), late_runtime).await;
                let page = page.map_err(LogError::Runtime)?;
                if page.lines.is_empty() {
                    break;
                }
                kept += page.lines.iter().filter(|line| keeps(line)).count() as u64;
                (next, left) = (page.next, left - page.lines.len() as u64);
            }
        }
        let from = LogCursor::of(second, before);
        self.behind = Behind::new(from);
        self.position = Position { number: None, skip: 0, kept: LogCursor::of(second, kept), cursor: Some(from) };
        let mut read = Vec::with_capacity(lines.len());
        for followed in lines {
            self.behind.push(&followed.line, followed.next);
            read.extend(self.live(followed.line));
        }
        Ok(read)
    }

    /// Reads what is kept of the log: the store, or the tail in the job's end. `gone` is false when this node may have
    /// the container and cannot say it.
    async fn read_store(&mut self, at: &JobLog, max: u32, gone: bool) -> Result<Batch, LogError> {
        let name = at.name.as_ref().filter(|_| at.in_store).map(|(name, _)| name.as_str());
        let store = self.places.store.clone().zip(name);
        let end = match &store {
            Some((store, name)) => log_end(&**store, name).await?,
            None => LogEnd::default(),
        };
        // Nothing to be the last lines of: each line from now on is a new one.
        if end.lines == 0 && !at.ended && (at.unstarted || gone && store.is_some()) {
            self.tail = None;
        }
        let has_tail = at.ended && !at.tail.is_empty();
        let source = match end.lines {
            0 if has_tail => ContainerLogSource::Tail,
            0 => ContainerLogSource::None,
            _ => ContainerLogSource::Store,
        };
        let mut batch = Batch { source, lines: Vec::new(), more: false, ended: at.ended, cut: false, follow: false };
        // A store without the last lines has only the first ones, so its end is not that of the log.
        let part = end.cut || at.stored != Stored::Whole;
        let from_start = self.tail.is_none() && self.position() == Some(Position::START);
        if has_tail && (from_start && end.lines == 0 || self.tail.is_some() && (end.lines == 0 || part)) {
            batch.source = ContainerLogSource::Tail;
            let lines: Vec<&str> = at.tail.lines().collect();
            let skip = self.tail.take().map_or(0, |tail| lines.len().saturating_sub(tail as usize));
            let kept = |text: &&str| ReadLine { text: ReadText::Kept((*text).to_owned()), position: None, live: false };
            batch.lines = lines[skip..].iter().map(kept).collect();
            return Ok(batch);
        }
        if let Some(tail) = self.tail.filter(|_| end.lines > 0) {
            let number = Some(end.lines.saturating_sub(tail.into()));
            (self.position, self.tail) = (Position { number, ..Position::START }, None);
        }
        if let Some((store, name)) = store {
            if self.position.number.is_none() {
                self.position.number = self.find(&*store, name, &end).await?;
            }
            if self.position.skip > 0 {
                let number = self.position.number.map(|number| number + self.position.skip);
                self.position = Position { number, skip: 0, cursor: None, ..self.position };
            }
            if let Some(number) = self.position.number.filter(|number| *number < end.lines) {
                let lines = read_logs(&*store, name, number, max).await?;
                batch.more = lines.len() == max as usize;
                batch.lines = self.stored(lines, &end);
            }
        }
        let behind = self.position.number.is_none_or(|number| number + self.position.skip > end.lines);
        let lost = match at.stored {
            Stored::Whole => behind && batch.lines.is_empty(),
            Stored::Unknown => behind || end.lines > 0,
            Stored::Part => true,
        };
        batch.cut = !batch.more && !self.whole && (end.cut || at.ended && lost);
        Ok(batch)
    }

    /// The number of the first stored line after a position without a number, or of the next one that will be stored;
    /// `None` while the store is not that far. The next search goes on from there.
    async fn find(&mut self, store: &dyn OutputStore, name: &str, end: &LogEnd) -> Result<Option<u64>, LogError> {
        let kept = self.position.kept;
        let search = self.search.take().filter(|search| search.kept == kept);
        let mut search = search.unwrap_or(Search { kept, seen: 0, number: 0 });
        while search.number < end.lines {
            let lines = read_logs(store, name, search.number, PAGE_LINES).await?;
            if lines.is_empty() {
                break;
            }
            for stored in lines {
                search.number = stored.number + 1;
                if stored.line.time.timestamp() < kept.second() {
                    continue;
                }
                if kept.skipped() == 0 {
                    return Ok(Some(stored.number));
                }
                search.seen += 1;
                if search.seen == kept.skipped() {
                    return Ok(Some(search.number));
                }
            }
        }
        // The store dropped every line of the reader's seconds so far. It is that far once its cursor is.
        let passed = end.read_from().is_some_and(|end| end.second() >= kept.second() && end.skipped() > 0);
        if kept.skipped() == 0 && passed {
            return Ok(Some(search.number));
        }
        self.search = Some(search);
        Ok(None)
    }

    /// Moves on over `lines` of the store with the end `end`. Only its last line has a cursor.
    fn stored(&mut self, lines: Vec<StoredLine>, end: &LogEnd) -> Vec<ReadLine> {
        let read = lines.into_iter().map(|stored| {
            let number = stored.number + 1;
            let cursor = end.read_from().filter(|_| number == end.lines);
            self.position = Position { number: Some(number), cursor, ..self.position };
            ReadLine { text: ReadText::Line(stored.line), position: Some(self.position), live: false }
        });
        read.collect()
    }

    /// Moves on over `line` of the container, to the place behind it; none for one that is dropped.
    fn live(&mut self, line: LogLine) -> Option<ReadLine> {
        let keeps = self.rule.as_ref().is_none_or(|keeps| keeps(&line));
        let at = &mut self.position;
        let cursor = self.behind.cursor();
        at.cursor = Some(cursor);
        if self.rule.is_none() {
            at.kept = cursor;
        } else if keeps {
            at.kept = at.kept.counting(&line);
        }
        if keeps {
            at.number = at.number.map(|number| number + 1);
        }
        if at.skip > 0 {
            at.skip -= u64::from(keeps);
            return None;
        }
        Some(ReadLine { text: ReadText::Line(line), position: Some(*at), live: true })
    }

    /// The cursor for the runtime: `None` for the first line.
    fn runtime_cursor(&self) -> Option<LogCursor> {
        self.position.cursor.filter(|cursor| *cursor != LogCursor::START)
    }

    /// Whether this reader follows: a stream, of a log that can be followed, with one of the places.
    fn may_follow(&mut self) -> bool {
        if self.streams && !self.no_follow && self.permit.is_none() {
            self.permit = Arc::clone(&self.places.follows).try_acquire_owned().ok();
        }
        self.permit.is_some()
    }
}

/// The wait after `errors` errors in a row: 1 second, doubling, at most 30.
pub fn backoff(errors: u32) -> Duration {
    1u32.checked_shl(errors.saturating_sub(1))
        .and_then(|factor| FIRST_BACKOFF.checked_mul(factor))
        .map_or(MAX_BACKOFF, |wait| wait.min(MAX_BACKOFF))
}

/// The place after `lines`, which follow `start` in the container `name`, from the second before their latest one, so
/// that the lines to skip do not add up from page to page. `None` when `start` is not before that second.
async fn later_place(
    runtime: &dyn ContainerRuntime,
    name: &str,
    start: LogCursor,
    lines: &[LogLine],
) -> Result<Option<LogCursor>, LogError> {
    let seconds = || lines.iter().map(|line| line.time.timestamp());
    let latest = seconds().max();
    let Some(second) = seconds().filter(|second| Some(*second) < latest && *second > start.second()).max() else {
        return Ok(None);
    };
    // The runtime alone knows how many lines of that second come before these.
    let upto = seconds().rposition(|line| line == second).map_or(0, |at| at + 1);
    let page = runtime.logs_since(name, Some(start).filter(|start| *start != LogCursor::START), upto as u32);
    let page = in_time(page, late_runtime).await.map_err(LogError::Runtime)?;
    Ok(Some(lines[upto..].iter().fold(page.next, LogCursor::counting)))
}

/// Whether `runtime` has the container `name` of a job with the prefix `prefix`. The label of the prefix says that it
/// is that job's: the actor puts it on every container it makes.
async fn has_container(runtime: &dyn ContainerRuntime, name: &str, prefix: &str) -> Result<bool, ContainerError> {
    let label = Label::new(PREFIX_LABEL, prefix);
    let answer = tokio::time::timeout(WAIT, runtime.has_label(name, &label)).await;
    let late = |_| late_runtime(format!("no answer within {WAIT:?}"));
    answer.map_err(late)?.map(|labelled| labelled == Some(true))
}

/// The same; a runtime that fails, or does not say within 2 seconds, has none.
#[cfg(feature = "http")]
pub(crate) async fn is_here(runtime: &dyn ContainerRuntime, name: &str, prefix: &str) -> bool {
    has_container(runtime, name, prefix).await.unwrap_or_else(|e| {
        unanswered(name, &e);
        false
    })
}

/// At debug, as each look of each reader asks, also on a node that has no runtime at all.
fn unanswered(name: &str, error: &ContainerError) {
    tracing::debug!("The container runtime did not say whether it has the container {name}: {error}");
}

/// The answer of `read`, or `late` when it takes longer than `READ_WAIT`.
pub async fn in_time<T, E>(read: impl Future<Output = Result<T, E>>, late: fn(String) -> E) -> Result<T, E> {
    let answer = tokio::time::timeout(READ_WAIT, read).await;
    answer.unwrap_or_else(|_| Err(late(format!("no answer within {READ_WAIT:?}"))))
}

fn late_runtime(why: String) -> ContainerError {
    ContainerError::new(ErrorKind::DaemonUnavailable, why)
}

/// The error of an output store that did not answer in time.
pub fn late_store(why: String) -> OutputError {
    OutputError::new(OutputErrorKind::Unavailable, why)
}

async fn log_end(store: &dyn OutputStore, name: &str) -> Result<LogEnd, LogError> {
    in_time(store.log_end(name), late_store).await.map_err(LogError::Outputs)
}

async fn read_logs(store: &dyn OutputStore, name: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, LogError> {
    in_time(store.read_logs(name, from, limit), late_store).await.map_err(LogError::Outputs)
}
