//! Log pages and follows: [`LogPage`], [`FollowedLine`], [`LogFollow`], [`LogLine`], [`LogStream`], the opaque
//! [`LogCursor`], and the private pager and counter that both runtimes feed, so the fake pages and follows exactly as
//! Docker does.

use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::pin::Pin;
use std::str::FromStr;

use cicada::time::Timestamp;
use futures_core::Stream;
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{ContainerError, ErrorKind};

/// The most lines one [`logs_since`](crate::ContainerRuntime::logs_since) call returns; `max_lines` is 1 to this.
pub const LOG_PAGE_MAX: u32 = 1000;

/// A page of log lines from [`logs_since`](crate::ContainerRuntime::logs_since), and the cursor to read on from.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogPage {
    /// The lines, in log order. Fewer than `max_lines` means the call read everything there is now.
    pub lines: Vec<LogLine>,
    /// The cursor to call again with; the cursor given, or the start, when `lines` is empty.
    pub next: LogCursor,
    /// Whether the log is cut after these lines: set by a writer that stops at its cap before it gives the page to
    /// [`append_logs`](crate::OutputStore::append_logs), which stores it. A runtime never sets it.
    pub cut: bool,
}

impl LogPage {
    /// A page of `lines` that reads on from `next`, not cut.
    pub fn new(lines: Vec<LogLine>, next: LogCursor) -> Self {
        Self { lines, next, cut: false }
    }

    /// The bytes of the lines' texts together, as [`LogEnd::bytes`](crate::LogEnd::bytes) counts them.
    pub fn text_bytes(&self) -> u64 {
        self.lines.iter().map(|line| line.text.len() as u64).sum()
    }
}

/// A line of [`follow_logs`](crate::ContainerRuntime::follow_logs), and the cursor after it: the cursor
/// [`logs_since`](crate::ContainerRuntime::logs_since) would give after that line, so a follower that keeps it goes on
/// from there, with either call, without a gap or a repeat.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowedLine {
    /// The line.
    pub line: LogLine,
    /// The cursor to read on from after it.
    pub next: LogCursor,
}

impl FollowedLine {
    /// The line `line`, after which a read goes on from `next`.
    pub fn new(line: LogLine, next: LogCursor) -> Self {
        Self { line, next }
    }
}

/// The stream of [`follow_logs`](crate::ContainerRuntime::follow_logs): each line with the cursor after it, in log
/// order, until the log ends. Read it with any `StreamExt`; dropping it closes the read.
pub type LogFollow = Pin<Box<dyn Stream<Item = Result<FollowedLine, ContainerError>> + Send>>;

/// One log line: its time, its stream and its text as lossy UTF-8 without the newline. Its serde form, for a store
/// that writes it: `{"time": "<RFC 3339>", "stream": "out" | "err", "text": "…"}`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLine {
    /// When the runtime stamped it.
    pub time: Timestamp,
    /// Which stream wrote it.
    pub stream: LogStream,
    /// Its text, without the newline.
    pub text: String,
}

impl LogLine {
    /// The line `text` on `stream`, stamped `time`.
    pub fn new(time: Timestamp, stream: LogStream, text: impl Into<String>) -> Self {
        Self { time, stream, text: text.into() }
    }
}

/// The stream a [`LogLine`] came from; `out` or `err` in serde.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogStream {
    /// Standard output.
    Out,
    /// Standard error.
    Err,
}

/// Where a [`logs_since`](crate::ContainerRuntime::logs_since) reads on from. Opaque: keep it as the string of
/// `Display` (or serde, which writes the same string) and give it back by `FromStr`; a string that is not a cursor
/// fails with `InvalidSpec`. Its form is kept across the patch releases of a minor version and means the same on
/// every runtime of the crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LogCursor {
    /// The Unix second the read starts from.
    second: i64,
    /// How many lines of the stream from `second` come before the cursor.
    skip: u64,
}

impl LogCursor {
    /// The cursor of the first line.
    pub(crate) const START: Self = Self { second: 0, skip: 0 };

    /// A cursor of the first line that differs from every other, for the start of a stored log: its second is a random
    /// one before 1970, which no line has. A runtime never gets it: [`LogEnd::read_from`](crate::LogEnd::read_from).
    pub(crate) fn new_start() -> Self {
        let random = RandomState::new().hash_one(());
        Self { second: -1 - (random >> 33) as i64, skip: 0 }
    }

    /// Whether [`new_start`](Self::new_start) made it.
    pub(crate) fn is_new_start(self) -> bool {
        self.second < 0
    }

    /// The cursor after the first `skip` lines that are stamped in `second` or after it.
    pub(crate) fn of(second: i64, skip: u64) -> Self {
        Self { second, skip }
    }

    /// How many lines, stamped at its second or after it, come before this cursor.
    pub(crate) fn skipped(self) -> u64 {
        self.skip
    }

    /// This cursor after `line` too, for one that comes next: it still reads from the same second, and skips one line
    /// more, unless a read from that second does not give `line`.
    pub(crate) fn counting(self, line: &LogLine) -> Self {
        Self { skip: self.skip + u64::from(line.time.timestamp() >= self.second), ..self }
    }

    /// The Unix second a read from this cursor starts from: Docker's `since`. 0 for a [`new_start`](Self::new_start),
    /// which a host's own code can still pass on from [`LogEnd::cursor`](crate::LogEnd::cursor).
    pub(crate) fn second(self) -> i64 {
        self.second.max(0)
    }
}

impl fmt::Display for LogCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.second, self.skip)
    }
}

impl FromStr for LogCursor {
    type Err = ContainerError;

    fn from_str(text: &str) -> Result<Self, ContainerError> {
        let parsed = text
            .split_once(':')
            .and_then(|(second, skip)| Some(Self { second: second.parse().ok()?, skip: skip.parse().ok()? }))
            .filter(|cursor| cursor.to_string() == text); // one spelling per cursor: no `+`, no leading zeros
        parsed.ok_or_else(|| ContainerError::new(ErrorKind::InvalidSpec, format!("{text:?} is not a log cursor")))
    }
}

impl Serialize for LogCursor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for LogCursor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        text.parse().map_err(|e: ContainerError| serde::de::Error::custom(e.message))
    }
}

impl JsonSchema for LogCursor {
    fn schema_name() -> Cow<'static, str> {
        "LogCursor".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        String::json_schema(generator)
    }
}

/// `InvalidSpec` for a page size outside 1 to [`LOG_PAGE_MAX`].
pub(crate) fn check_max_lines(name: &str, max_lines: u32) -> Result<(), ContainerError> {
    if (1..=LOG_PAGE_MAX).contains(&max_lines) {
        Ok(())
    } else {
        Err(ContainerError::new(
            ErrorKind::InvalidSpec,
            format!("logs of {name}: max_lines is {max_lines}, not 1 to {LOG_PAGE_MAX}"),
        ))
    }
}

/// Counts the lines of a read from a cursor's second, in log order (design of `logs_since`, decisions 1 and 6): it
/// drops every line stamped before that second, whatever the runtime's filter let through, and skips the lines the
/// cursor counts. The cursor after a line holds that line's second and the number of lines up to it, the skipped ones
/// too, stamped at or after that second. [`Pager`] and every follow count with it, so both give the same cursors.
pub(crate) struct Counter {
    cursor: LogCursor,
    /// Lines counted so far, the skipped ones too.
    seen: u64,
    /// How many of the counted lines fall in each second.
    per_second: BTreeMap<i64, u64>,
}

impl Counter {
    /// A counter from `cursor` (the start for `None`).
    pub(crate) fn new(cursor: Option<LogCursor>) -> Self {
        Self { cursor: cursor.unwrap_or(LogCursor::START), seen: 0, per_second: BTreeMap::new() }
    }

    /// The cursor the read started from.
    pub(crate) fn cursor(&self) -> LogCursor {
        self.cursor
    }

    /// Counts the next line of the read: the cursor after it when it comes after the cursor, `None` when it is
    /// dropped or skipped.
    pub(crate) fn push(&mut self, line: &LogLine) -> Option<LogCursor> {
        let second = line.time.timestamp();
        if second < self.cursor.second {
            return None;
        }
        self.seen += 1;
        *self.per_second.entry(second).or_default() += 1;
        (self.seen > self.cursor.skip)
            .then(|| LogCursor { second, skip: self.per_second.range(second..).map(|(_, count)| count).sum() })
    }

    /// The line `line` with the cursor after it, when it comes after the cursor.
    pub(crate) fn follow(&mut self, line: LogLine) -> Option<FollowedLine> {
        self.push(&line).map(|next| FollowedLine::new(line, next))
    }
}

/// The place of a reader that also gets lines stamped a little too early, as Docker keeps stdout and stderr apart and
/// their times can go back. A runtime's cursor starts from the second of its last line, so a line that comes after it
/// and is stamped in the second before is lost. This one starts from the second before that one in the log, and from
/// the start of the log until it has two.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Behind {
    cursor: LogCursor,
    /// The runtime's cursor of the latest second.
    newest: LogCursor,
}

impl Behind {
    /// The place of `cursor`.
    pub(crate) fn new(cursor: LogCursor) -> Self {
        Self { cursor, newest: cursor }
    }

    /// The cursor to read on from.
    pub(crate) fn cursor(&self) -> LogCursor {
        self.cursor
    }

    /// Moves past the next `line`, after which the runtime's cursor is `next`.
    pub(crate) fn push(&mut self, line: &LogLine, next: LogCursor) {
        if next.second <= self.newest.second {
            (self.cursor, self.newest) = (self.cursor.counting(line), self.newest.counting(line));
            return;
        }
        self.cursor = self.newest.counting(line);
        self.newest = next;
    }
}

/// Builds a page from the lines of a read from the cursor's second, in log order, as [`Counter`] counts them, taking
/// up to `max_lines`. The next cursor is the one after the last line taken.
pub(crate) struct Pager {
    counter: Counter,
    max_lines: usize,
    lines: Vec<LogLine>,
    /// The cursor after the last line taken.
    next: Option<LogCursor>,
}

impl Pager {
    /// A pager from `cursor` (the start for `None`) for pages of up to `max_lines` lines.
    pub(crate) fn new(cursor: Option<LogCursor>, max_lines: u32) -> Self {
        Self { counter: Counter::new(cursor), max_lines: max_lines as usize, lines: Vec::new(), next: None }
    }

    /// Whether the page holds `max_lines` lines: the caller stops reading.
    pub(crate) fn is_full(&self) -> bool {
        self.lines.len() >= self.max_lines
    }

    /// Takes the next line of the read; ignored once the page is full.
    pub(crate) fn push(&mut self, line: LogLine) {
        if self.is_full() {
            return;
        }
        if let Some(next) = self.counter.push(&line) {
            self.lines.push(line);
            self.next = Some(next);
        }
    }

    /// The page, and its next cursor.
    pub(crate) fn finish(self) -> LogPage {
        let next = self.next.unwrap_or_else(|| self.counter.cursor());
        LogPage::new(self.lines, next)
    }
}

/// The last lines of a read, each with the cursor after it, as [`Counter`] gives it.
pub(crate) struct Tail {
    counter: Counter,
    max_lines: usize,
    lines: VecDeque<FollowedLine>,
}

impl Tail {
    /// The last `max_lines` lines of a read from `cursor` (the start for `None`).
    pub(crate) fn new(cursor: Option<LogCursor>, max_lines: u32) -> Self {
        Self { counter: Counter::new(cursor), max_lines: max_lines as usize, lines: VecDeque::new() }
    }

    /// Takes the next line of the read.
    pub(crate) fn push(&mut self, line: LogLine) {
        if let Some(followed) = self.counter.follow(line) {
            if self.lines.len() == self.max_lines {
                self.lines.pop_front();
            }
            self.lines.push_back(followed);
        }
    }

    /// The last lines, oldest first.
    pub(crate) fn finish(self) -> Vec<FollowedLine> {
        self.lines.into()
    }
}

/// The page of `lines`, a whole read from the cursor's second, as [`Pager`] builds it.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn page(lines: impl IntoIterator<Item = LogLine>, cursor: Option<LogCursor>, max_lines: u32) -> LogPage {
    let mut pager = Pager::new(cursor, max_lines);
    for line in lines {
        if pager.is_full() {
            break;
        }
        pager.push(line);
    }
    pager.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line stamped at Unix second `second` plus `micros`.
    fn at(second: i64, micros: i64, stream: LogStream, text: &str) -> LogLine {
        LogLine::new(cicada::time::from_micros(second * 1_000_000 + micros), stream, text)
    }

    fn out(second: i64, text: &str) -> LogLine {
        at(second, 0, LogStream::Out, text)
    }

    fn texts(page: &LogPage) -> Vec<&str> {
        page.lines.iter().map(|line| line.text.as_str()).collect()
    }

    fn cursor(text: &str) -> LogCursor {
        text.parse().unwrap()
    }

    /// Reads `log` to the end in pages of `max_lines`, as a follower would, each read seeing the lines from the
    /// cursor's second as Docker's filter on older engines gives them.
    fn read_all(log: &[LogLine], max_lines: u32) -> Vec<String> {
        let mut texts = Vec::new();
        let mut next = None;
        loop {
            let from = next.map_or(0, LogCursor::second);
            let read = log.iter().filter(|line| line.time.timestamp() >= from).cloned();
            let page = page(read, next, max_lines);
            texts.extend(page.lines.iter().map(|line| line.text.clone()));
            next = Some(page.next);
            if page.lines.len() < max_lines as usize {
                return texts;
            }
        }
    }

    #[test]
    fn every_new_start_is_another_cursor_of_the_first_line() {
        let (one, two) = (LogCursor::new_start(), LogCursor::new_start());
        assert_ne!(one, two);
        assert_eq!(cursor(&one.to_string()), one, "it is kept as a string");
        let log = [out(0, "a"), out(100, "b")];
        assert_eq!(page(log.clone(), Some(one), 10), page(log, None, 10));
    }

    #[test]
    fn lines_sharing_a_second_come_once_each_in_every_page_size() {
        let log: Vec<LogLine> = (0..50)
            .map(|i| at(100 + i / 20, i, if i % 3 == 0 { LogStream::Err } else { LogStream::Out }, &i.to_string()))
            .collect();
        let all: Vec<String> = (0..50).map(|i| i.to_string()).collect();
        for max_lines in [1, 2, 7, 20, 49, 50, 51, 1000] {
            assert_eq!(read_all(&log, max_lines), all, "max_lines {max_lines}");
        }
    }

    #[test]
    fn lines_out_of_time_order_within_a_second_come_once_each() {
        let log = vec![
            at(100, 500, LogStream::Out, "a"),
            at(100, 100, LogStream::Err, "b"),
            at(101, 0, LogStream::Out, "c"),
            at(101, 900, LogStream::Err, "d"),
            at(101, 200, LogStream::Out, "e"),
            at(102, 0, LogStream::Out, "f"),
        ];
        for max_lines in 1..=7 {
            assert_eq!(read_all(&log, max_lines), ["a", "b", "c", "d", "e", "f"], "max_lines {max_lines}");
        }
    }

    #[test]
    fn a_page_cut_in_a_second_counts_the_lines_of_that_second() {
        let log = vec![out(100, "a"), out(101, "b"), out(101, "c"), out(101, "d")];
        let first = page(log.clone(), None, 3);
        assert_eq!(texts(&first), ["a", "b", "c"]);
        assert_eq!(first.next, cursor("101:2"));
        let read: Vec<LogLine> = log.into_iter().filter(|line| line.time.timestamp() >= 101).collect();
        let second = page(read, Some(first.next), 3);
        assert_eq!(texts(&second), ["d"]);
        assert_eq!(second.next, cursor("101:3"));
    }

    #[test]
    fn the_skipped_lines_count_in_the_next_cursor() {
        // From 101:2, the next page ends in the same second: its count holds the two skipped lines too.
        let read = vec![out(101, "b"), out(101, "c"), out(101, "d"), out(101, "e"), out(102, "f")];
        let page = page(read, Some(cursor("101:2")), 2);
        assert_eq!(texts(&page), ["d", "e"]);
        assert_eq!(page.next, cursor("101:4"));
    }

    #[test]
    fn an_empty_read_keeps_the_cursor() {
        assert_eq!(page(Vec::new(), None, 5), LogPage::new(Vec::new(), cursor("0:0")));
        let given = cursor("101:3");
        let read = vec![out(101, "a"), out(101, "b"), out(101, "c")];
        assert_eq!(page(read, Some(given), 5), LogPage::new(Vec::new(), given));
    }

    #[test]
    fn a_repeated_cursor_gives_the_same_page() {
        let read = vec![out(100, "a"), out(100, "b"), out(101, "c"), out(101, "d")];
        let given = Some(cursor("100:1"));
        assert_eq!(page(read.clone(), given, 2), page(read, given, 2));
    }

    #[test]
    fn a_line_stamped_before_the_cursor_second_is_dropped_and_nothing_comes_again() {
        // A (T), then B stamped T-1 but written after A, then C (T): Docker's `since=T` on moby master gives all three.
        let (a, b, c) = (out(200, "A"), out(199, "B"), out(200, "C"));
        let from_start = page(vec![a.clone(), b.clone(), c.clone()], None, 3);
        assert_eq!(texts(&from_start), ["A", "B", "C"]);
        assert_eq!(from_start.next, cursor("200:2"), "B is before second 200, so it is not counted");
        let again = page(vec![a, b, c, out(200, "D")], Some(from_start.next), 3);
        assert_eq!(texts(&again), ["D"], "B dropped, A and C skipped, C not again");
    }

    #[test]
    fn a_page_stops_at_max_lines() {
        let read: Vec<LogLine> = (0..10).map(|i| out(100, &i.to_string())).collect();
        let mut pager = Pager::new(None, 4);
        for line in read {
            pager.push(line);
        }
        assert!(pager.is_full());
        let page = pager.finish();
        assert_eq!(texts(&page), ["0", "1", "2", "3"]);
        assert_eq!(page.next, cursor("100:4"));
    }

    #[test]
    fn a_followed_line_carries_the_cursor_a_page_ending_there_gives() {
        let log = vec![
            at(100, 500, LogStream::Out, "a"),
            at(100, 100, LogStream::Err, "b"),
            at(101, 0, LogStream::Out, "c"),
            at(99, 900, LogStream::Err, "d"),
            at(101, 200, LogStream::Out, "e"),
            at(102, 0, LogStream::Out, "f"),
        ];
        for from in [None, Some(cursor("100:1")), Some(cursor("101:1"))] {
            let mut counter = Counter::new(from);
            let followed: Vec<FollowedLine> = log.iter().cloned().filter_map(|line| counter.follow(line)).collect();
            for (taken, line) in followed.iter().enumerate() {
                let page = page(log.clone(), from, taken as u32 + 1);
                assert_eq!(page.lines.last(), Some(&line.line), "{from:?} {taken}");
                assert_eq!(page.next, line.next, "{from:?} {taken}");
            }
            let rest = page(log.clone(), from, 1000);
            assert_eq!(followed.iter().map(|f| f.line.clone()).collect::<Vec<_>>(), rest.lines, "{from:?}");
        }
    }

    #[test]
    fn the_tail_has_the_cursors_of_a_follow_from_the_start() {
        let log = [
            out(100, "a"),
            out(100, "b"),
            at(101, 0, LogStream::Out, "c"),
            at(100, 900, LogStream::Err, "d"),
            out(101, "e"),
        ];
        let mut counter = Counter::new(None);
        let all: Vec<FollowedLine> = log.iter().cloned().filter_map(|line| counter.follow(line)).collect();
        for max_lines in 1..=6 {
            let mut tail = Tail::new(None, max_lines);
            log.iter().cloned().for_each(|line| tail.push(line));
            assert_eq!(tail.finish(), all[5usize.saturating_sub(max_lines as usize)..], "{max_lines}");
        }
    }

    /// Lines that are stamped up to one second of the log too early: the place after each line, reached from any
    /// earlier place, reads on with the next one.
    #[test]
    fn a_place_behind_reads_on_with_the_next_line_also_when_times_go_back() {
        let seconds = [100, 101, 100, 101, 101, 105, 101, 105, 106, 105, 200, 106, 200, 200];
        let log: Vec<LogLine> = seconds.iter().zip(0..).map(|(second, n)| out(*second, &n.to_string())).collect();
        let mut places = vec![(0, LogCursor::START)];
        while let Some((from, cursor)) = places.pop() {
            let mut counter = Counter::new(Some(cursor));
            let mut behind = Behind::new(cursor);
            let rest: Vec<FollowedLine> = log.iter().cloned().filter_map(|line| counter.follow(line)).collect();
            let expected: Vec<String> = (from..log.len()).map(|n| n.to_string()).collect();
            assert_eq!(rest.iter().map(|f| f.line.text.clone()).collect::<Vec<_>>(), expected, "{cursor}");
            for (followed, after) in rest.iter().zip(from + 1..) {
                behind.push(&followed.line, followed.next);
                places.push((after, behind.cursor()));
            }
        }
    }

    #[test]
    fn a_cursor_round_trips_through_its_string_and_json() {
        for text in ["0:0", "1764000000:12", "-5:3"] {
            let parsed = cursor(text);
            assert_eq!(parsed.to_string(), text);
            let json = serde_json::to_string(&parsed).unwrap();
            assert_eq!(json, format!("\"{text}\""));
            assert_eq!(serde_json::from_str::<LogCursor>(&json).unwrap(), parsed);
        }
        let schema = serde_json::to_value(schemars::schema_for!(LogCursor)).unwrap();
        assert_eq!(schema["type"], "string", "{schema}");
    }

    #[test]
    fn a_string_that_is_not_a_cursor_is_invalid_spec() {
        for text in ["", "5", "5:", ":5", "a:1", "1:b", "1:2:3", "1:-2", "+1:2", "01:2", "1:02", " 1:2"] {
            let error = text.parse::<LogCursor>().unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidSpec, "{text:?}");
        }
        assert!(serde_json::from_str::<LogCursor>("\"x\"").is_err());
        assert!(serde_json::from_str::<LogCursor>("5").is_err());
    }

    #[test]
    fn max_lines_is_one_to_the_bound() {
        assert!(check_max_lines("job-1", 1).is_ok());
        assert!(check_max_lines("job-1", LOG_PAGE_MAX).is_ok());
        for bad in [0, LOG_PAGE_MAX + 1] {
            assert_eq!(check_max_lines("job-1", bad).unwrap_err().kind, ErrorKind::InvalidSpec);
        }
    }
}
