//! How results are shown: the columns of each API view (shared by the CLI table and the TUI), the table printer, JSON
//! and YAML.

use std::io::Write;

use chrono::Utc;
use cicada::ActorAddress;
use cicada::api::containers::{ContainerFileView, ContainerSummaryView, ContainerView};
use cicada::api::flows::{FlowRunView, FlowStepView};
use cicada::api::{
    ActorView, MailboxMessageView, MessageStatusView, MessageView, NodeDetailView, NodeView, OutcomeView,
    ProjectedRowView, ProjectionView, RunningTurnView, StatsView, StoredProjectionVersionView, StoredProjectionView,
    TypeStatsView, TypeView, WatchView, WorkerView,
};
use cicada::runtime::NodeSettings;
use cicada::time::{Timestamp, format_instant};
use clap::ValueEnum;
use serde::Serialize;
use serde_json::Value;

/// The `-o` formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    /// Aligned columns.
    Table,
    /// Aligned columns, more of them, and full instants.
    Wide,
    /// The API's JSON view, pretty-printed.
    Json,
    /// The API's view as YAML.
    Yaml,
}

/// The table columns of a view.
pub trait Columns {
    /// The column names.
    fn headers(wide: bool) -> Vec<&'static str>;
    /// This item's cells, one per header. Instants are an age relative to `now`, or full ISO-8601 when `wide`.
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String>;
}

/// Writes `items` in `format`: a table, or a JSON / YAML array.
pub fn list<T: Columns + Serialize>(out: &mut (dyn Write + Send), format: Format, items: &[T]) -> anyhow::Result<()> {
    match format {
        Format::Table | Format::Wide => {
            let wide = format == Format::Wide;
            let now = Utc::now();
            let rows: Vec<_> = items.iter().map(|i| i.cells(wide, now)).collect();
            out.write_all(table(&T::headers(wide), &rows).as_bytes())?;
        }
        Format::Json | Format::Yaml => structured(out, format, items)?,
    }
    Ok(())
}

/// Writes one item in `format`; a table has one row.
pub fn one<T: Columns + Serialize>(out: &mut (dyn Write + Send), format: Format, item: &T) -> anyhow::Result<()> {
    match format {
        Format::Table | Format::Wide => list(out, format, std::slice::from_ref(item)),
        Format::Json | Format::Yaml => structured(out, format, item),
    }
}

/// Writes `value` as pretty JSON, or as YAML for any other format.
pub fn structured<T: Serialize + ?Sized>(
    out: &mut (dyn Write + Send),
    format: Format,
    value: &T,
) -> anyhow::Result<()> {
    if format == Format::Json {
        writeln!(out, "{}", serde_json::to_string_pretty(value)?)?;
    } else {
        write!(out, "{}", serde_norway::to_string(value)?)?;
    }
    Ok(())
}

/// Aligns `rows` under `headers`, two spaces between columns, no trailing spaces; each cell is [`escaped`].
pub fn table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let rows: Vec<Vec<String>> = rows.iter().map(|row| row.iter().map(|cell| escaped(cell)).collect()).collect();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in &rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    let line = |cells: Vec<&str>| {
        let padded: Vec<String> = cells.iter().zip(&widths).map(|(c, w)| format!("{c:<w$}")).collect();
        padded.join("  ").trim_end().to_owned() + "\n"
    };
    let mut text = line(headers.to_vec());
    for row in &rows {
        text += &line(row.iter().map(String::as_str).collect());
    }
    text
}

/// A short age: `5s`, `3m`, `2h`, `4d` for a past instant, `in 5s` for a future one.
pub fn age(instant: Timestamp, now: Timestamp) -> String {
    let seconds = (now - instant).num_seconds();
    let (n, future) = (seconds.unsigned_abs(), seconds < 0);
    let short = match n {
        0..60 => format!("{n}s"),
        60..3600 => format!("{}m", n / 60),
        3600..172_800 => format!("{}h", n / 3600),
        _ => format!("{}d", n / 86_400),
    };
    if future { format!("in {short}") } else { short }
}

fn when(instant: Timestamp, wide: bool, now: Timestamp) -> String {
    if wide { format_instant(instant) } else { age(instant, now) }
}

fn maybe_when(instant: Option<Timestamp>, wide: bool, now: Timestamp) -> String {
    instant.map(|i| when(i, wide, now)).unwrap_or_else(|| "-".into())
}

/// The first line of `text`, cut to 60 characters unless `wide`; `-` for none.
fn brief(text: Option<&str>, wide: bool) -> String {
    let Some(text) = text else { return "-".into() };
    let first = text.lines().next().unwrap_or_default();
    match first.char_indices().nth(60) {
        Some((cut, _)) if !wide => format!("{}…", &first[..cut]),
        _ => first.to_owned(),
    }
}

/// `text` for one line of human output: each control character and each mark that turns the direction of text escaped
/// (`\n`, `\r`, `\t`, else `\u{hex}`), so that a stored value can neither break the line, nor drive the terminal, nor
/// show as another one.
pub(crate) fn escaped(text: &str) -> String {
    escaped_but(text, &[])
}

/// [`escaped`] for a text of several lines: its line breaks and tabs stay.
pub(crate) fn escaped_lines(text: &str) -> String {
    escaped_but(text, &['\n', '\t'])
}

/// [`escaped`] for a line that a program wrote: its tabs and its colours (`ESC [ … m`) stay.
pub(crate) fn escaped_program(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\u{1b}') {
        shown.push_str(&escaped_but(&rest[..at], &['\t']));
        rest = &rest[at..];
        let inner = rest[1..].strip_prefix('[').unwrap_or_default();
        let end = inner.find(|c: char| !c.is_ascii_digit() && c != ';' && c != ':');
        let colour = end.filter(|end| inner[*end..].starts_with('m'));
        // `ESC [`, the numbers and the `m`; or the ESC alone, escaped.
        let (sequence, after) = rest.split_at(colour.map_or(1, |end| end + 3));
        shown.push_str(&if colour.is_some() { sequence.to_owned() } else { escaped(sequence) });
        rest = after;
    }
    shown.push_str(&escaped_but(rest, &['\t']));
    shown
}

/// Whether `c` does something to the text around it: a control character, or a mark that turns its direction, with
/// which `exe.txt` can show for `txt.exe`.
fn acts(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn escaped_but(text: &str, kept: &[char]) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            c if !acts(c) || kept.contains(&c) => shown.push(c),
            '\n' => shown.push_str("\\n"),
            '\r' => shown.push_str("\\r"),
            '\t' => shown.push_str("\\t"),
            c => shown.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
        }
    }
    shown
}

/// `value` as one line of JSON for one cell of a table. JSON escapes U+0000 to U+001F but leaves DEL, the C1
/// controls and the marks that turn the direction of text as they are; this escapes those too, in JSON's form
/// (`\u007f`), so that the cell stays JSON and none of them reaches the terminal.
fn json_cell(value: &Value) -> String {
    let mut cell = String::new();
    for c in value.to_string().chars() {
        if acts(c) {
            cell.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            cell.push(c);
        }
    }
    cell
}

fn dash(text: Option<impl ToString>) -> String {
    text.map(|t| t.to_string()).unwrap_or_else(|| "-".into())
}

fn wide_cols(mut base: Vec<&'static str>, extra: &[&'static str], wide: bool) -> Vec<&'static str> {
    if wide {
        base.extend(extra);
    }
    base
}

impl Columns for ActorAddress {
    fn headers(_: bool) -> Vec<&'static str> {
        vec!["ADDRESS", "TYPE", "KEY"]
    }
    fn cells(&self, _: bool, _: Timestamp) -> Vec<String> {
        vec![self.to_string(), self.type_name().to_string(), self.key().to_owned()]
    }
}

impl Columns for ActorView {
    fn headers(wide: bool) -> Vec<&'static str> {
        wide_cols(vec!["ADDRESS", "VERSION", "PAUSED", "AGE"], &["PARENT", "PINNED-TO", "STATE"], wide)
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = vec![
            self.address.to_string(),
            self.version.to_string(),
            self.paused.to_string(),
            when(self.created_at, wide, now),
        ];
        if wide {
            cells.extend([dash(self.parent.as_ref()), dash(self.pinned_to.as_ref()), json_cell(&self.state)]);
        }
        cells
    }
}

/// A run in a list, which has no output: its table has no column for one.
#[derive(Serialize)]
#[serde(transparent)]
pub struct ListedRun(pub FlowRunView);

impl Columns for ListedRun {
    fn headers(wide: bool) -> Vec<&'static str> {
        let mut headers = FlowRunView::headers(wide);
        headers.retain(|header| *header != OUTPUT);
        headers
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let cells = FlowRunView::headers(wide).into_iter().zip(self.0.cells(wide, now));
        cells.filter(|(header, _)| *header != OUTPUT).map(|(_, cell)| cell).collect()
    }
}

const OUTPUT: &str = "OUTPUT";

impl Columns for FlowRunView {
    fn headers(wide: bool) -> Vec<&'static str> {
        let base = vec!["RUN", "STATUS", "WAITING", "RETRIES", "STUCK", "STARTED", "ENDED", "FAILURE"];
        wide_cols(base, &[OUTPUT, "NOT-RETRYABLE", "NEXT-TURN"], wide)
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = vec![
            self.run.to_string(),
            self.status.name().to_owned(),
            dash(self.waiting.as_ref()),
            self.retries.to_string(),
            dash(self.stuck.as_ref().map(|stuck| stuck.reason.name())),
            when(self.started_at, wide, now),
            maybe_when(self.ended_at, wide, now),
            brief(self.failure.as_deref(), wide),
        ];
        if wide {
            cells.extend([
                dash(self.output.as_ref().map(json_cell)),
                dash(self.not_retryable.as_ref()),
                maybe_when(self.next_turn_at, wide, now),
            ]);
        }
        cells
    }
}

impl Columns for FlowStepView {
    fn headers(wide: bool) -> Vec<&'static str> {
        wide_cols(
            vec!["STEP", "PHASE", "KIND", "STATUS", "AT", "UNTIL", "TO", "ERROR"],
            &["MESSAGE", "WAITS-FOR"],
            wide,
        )
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = vec![
            self.id.clone(),
            self.phase.name().to_owned(),
            self.kind.name().to_owned(),
            self.status.name().to_owned(),
            maybe_when(self.at, wide, now),
            maybe_when(self.until, wide, now),
            dash(self.to.as_ref()),
            brief(self.error.as_deref(), wide),
        ];
        if wide {
            let waits_for = (!self.waits_for.is_empty()).then(|| self.waits_for.join(" "));
            cells.extend([dash(self.message.as_ref()), dash(waits_for)]);
        }
        cells
    }
}

impl Columns for ContainerSummaryView {
    fn headers(wide: bool) -> Vec<&'static str> {
        wide_cols(vec!["JOB", "STATUS", "CODE", "CREATED", "STARTED", "ENDED"], &["NAME", "REMOVED", "PARENT"], wide)
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = vec![
            self.address.to_string(),
            self.status.name().to_owned(),
            dash(self.code),
            when(self.created_at, wide, now),
            maybe_when(self.started_at, wide, now),
            maybe_when(self.ended_at, wide, now),
        ];
        if wide {
            cells.extend([dash(self.name.as_ref()), self.removed.to_string(), dash(self.parent.as_ref())]);
        }
        cells
    }
}

impl Columns for ContainerView {
    fn headers(wide: bool) -> Vec<&'static str> {
        let mut headers = ContainerSummaryView::headers(wide);
        headers.extend(["LOG", "REASON"]);
        headers
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = self.summary.cells(wide, now);
        cells.extend([wire(&self.log.source), brief(self.end.as_ref().map(|end| end.reason.as_str()), wide)]);
        cells
    }
}

impl Columns for ContainerFileView {
    fn headers(_: bool) -> Vec<&'static str> {
        vec!["PATH", "SIZE", "MODE"]
    }
    fn cells(&self, _: bool, _: Timestamp) -> Vec<String> {
        vec![self.path.clone(), self.size.to_string(), format!("{:04o}", self.mode)]
    }
}

impl Columns for WatchView {
    fn headers(_: bool) -> Vec<&'static str> {
        vec!["TARGET", "WATCHER"]
    }
    fn cells(&self, _: bool, _: Timestamp) -> Vec<String> {
        vec![self.target.to_string(), self.watcher.to_string()]
    }
}

impl Columns for MessageView {
    fn headers(wide: bool) -> Vec<&'static str> {
        let extra = ["LOST", "FROM", "CAUSED-BY", "NOTIFICATION", "LAST-ERROR"];
        wide_cols(vec!["ID", "TO", "TYPE", "DUE", "ATTEMPT", "FAILURES"], &extra, wide)
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = vec![
            self.id.to_string(),
            self.to.to_string(),
            self.message_type.clone(),
            when(self.deliver_at, wide, now),
            self.attempt.to_string(),
            self.failures.to_string(),
        ];
        if wide {
            cells.extend([
                self.lost_claims.to_string(),
                dash(self.from.as_ref()),
                dash(self.caused_by.as_ref()),
                self.notification.to_string(),
                brief(self.last_error.as_deref(), true),
            ]);
        }
        cells
    }
}

impl Columns for MailboxMessageView {
    fn headers(wide: bool) -> Vec<&'static str> {
        let mut headers = vec!["STATE"];
        headers.extend(MessageView::headers(wide));
        headers
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = vec![wire(&self.state)];
        cells.extend(self.message.cells(wide, now));
        cells
    }
}

impl Columns for MessageStatusView {
    fn headers(wide: bool) -> Vec<&'static str> {
        let extra = ["NODE", "STARTED", "LEASE-UNTIL", "RETRIED-BY", "DISMISSED", "NOTIFICATION"];
        wide_cols(vec!["ID", "TO", "TYPE", "STATUS", "FAILURES", "FINISHED", "ERROR"], &extra, wide)
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = vec![
            self.id.to_string(),
            self.message.to.to_string(),
            self.message.message_type.clone(),
            wire(&self.status),
            self.failures.to_string(),
            maybe_when(self.finished_at, wide, now),
            brief(self.error.as_deref().or(self.last_error.as_deref()), wide),
        ];
        if wide {
            cells.extend([
                dash(self.node.as_ref()),
                maybe_when(self.started_at, true, now),
                maybe_when(self.lease_until, true, now),
                dash(self.retried_by.as_ref()),
                maybe_when(self.dismissed_at, true, now),
                self.message.notification.to_string(),
            ]);
        }
        cells
    }
}

impl Columns for OutcomeView {
    fn headers(wide: bool) -> Vec<&'static str> {
        let extra = ["NODE", "STARTED", "RETRIED-BY", "DISMISSED"];
        wide_cols(vec!["ID", "ACTOR", "TYPE", "STATUS", "FINISHED", "ERROR"], &extra, wide)
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = vec![
            self.id.to_string(),
            self.actor.to_string(),
            self.message.message_type.clone(),
            wire(&self.status),
            when(self.finished_at, wide, now),
            brief(self.error.as_deref(), wide),
        ];
        if wide {
            cells.extend([
                dash(self.node.as_ref()),
                maybe_when(self.started_at, true, now),
                dash(self.retried_by.as_ref()),
                maybe_when(self.dismissed_at, true, now),
            ]);
        }
        cells
    }
}

impl Columns for RunningTurnView {
    fn headers(_: bool) -> Vec<&'static str> {
        vec!["ACTOR", "MESSAGE", "NODE", "STARTED", "LEASE", "CANCEL-REQUESTED"]
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        vec![
            self.actor.to_string(),
            self.message_id.to_string(),
            self.node.to_string(),
            maybe_when(self.started_at, wide, now),
            when(self.lease_until, wide, now),
            self.cancel_requested.to_string(),
        ]
    }
}

impl Columns for NodeView {
    fn headers(wide: bool) -> Vec<&'static str> {
        wide_cols(
            vec!["ID", "HOSTNAME", "STATUS", "TURNS", "LAST-SEEN", "AGE"],
            &["HOSTED", "VERSION", "LABEL", "CONCURRENCY", "MAX-LOST-CLAIMS"],
            wide,
        )
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let mut cells = vec![
            self.id.to_string(),
            dash(self.hostname.as_ref()),
            wire(&self.status),
            self.running_turns.to_string(),
            when(self.last_seen, wide, now),
            when(self.started_at, wide, now),
        ];
        if wide {
            let settings = self.settings.as_ref();
            cells.extend([
                self.hosted.join(","),
                dash(self.cicada_version.as_ref()),
                dash(self.label.as_ref()),
                dash(settings.map(|s| s.concurrency.to_string()).as_ref()),
                dash(settings.map(|s| s.max_lost_claims.map_or(NO_LIMIT.to_owned(), |n| n.to_string())).as_ref()),
            ]);
        }
        cells
    }
}

/// A claim limit that is turned off, as `--max-lost-claims` takes it.
const NO_LIMIT: &str = "off";

/// The settings of a node, a row each, with the names and values of the JSON view.
pub fn settings_table(settings: &NodeSettings) -> String {
    let fields = serde_json::to_value(settings).expect("settings serialize");
    let rows = fields.as_object().into_iter().flatten().map(|(name, value)| {
        let value = match value {
            Value::Null => NO_LIMIT.to_owned(),
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        vec![name.clone(), value]
    });
    table(&["SETTING", "VALUE"], &rows.collect::<Vec<_>>())
}

/// The node's row; JSON and YAML show the whole view, with its turns.
impl Columns for NodeDetailView {
    fn headers(wide: bool) -> Vec<&'static str> {
        NodeView::headers(wide)
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        self.node.cells(wide, now)
    }
}

impl Columns for WorkerView {
    fn headers(wide: bool) -> Vec<&'static str> {
        wide_cols(
            vec!["ID", "LABEL", "HOSTNAME", "STATUS", "TURNS", "LAST-SEEN", "FIRST-SEEN", "TYPES"],
            &["RUNTIME", "VERSION", "APP-VERSION", "CONCURRENCY"],
            wide,
        )
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let about = self.about.clone().unwrap_or_default();
        let mut cells = vec![
            self.id.to_string(),
            dash(about.label.as_ref()),
            dash(about.hostname.as_ref()),
            wire(&self.status),
            self.running_turns.to_string(),
            when(self.last_seen, wide, now),
            when(self.first_seen, wide, now),
            self.hosted.join(","),
        ];
        if wide {
            cells.extend([
                dash(about.runtime.as_ref()),
                dash(about.client_version.as_ref()),
                dash(about.app_version.as_ref()),
                dash(about.concurrency.as_ref()),
            ]);
        }
        cells
    }
}

/// The version of a type (ADR 0100): `2`, or `2+1` with a base version.
fn type_version(view: &TypeView) -> String {
    match view.base_version {
        0 => view.version.to_string(),
        base => format!("{}+{base}", view.version),
    }
}

impl Columns for TypeView {
    fn headers(wide: bool) -> Vec<&'static str> {
        wide_cols(vec!["NAME", "VERSION", "PAUSED", "MESSAGES"], &["HASH"], wide)
    }
    fn cells(&self, wide: bool, _: Timestamp) -> Vec<String> {
        let messages = if wide {
            self.messages.keys().cloned().collect::<Vec<_>>().join(",")
        } else {
            self.messages.len().to_string()
        };
        let mut cells = vec![self.name.clone(), type_version(self), self.paused.to_string(), messages];
        if wide {
            cells.push(self.hash.clone());
        }
        cells
    }
}

impl Columns for TypeStatsView {
    fn headers(_: bool) -> Vec<&'static str> {
        vec!["TYPE", "ACTORS", "PAUSED", "RUNNING", "PENDING", "DUE", "OLDEST-DUE", "FAILED", "OPEN"]
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        vec![
            self.type_name.clone(),
            self.actors.to_string(),
            self.paused.to_string(),
            self.running.to_string(),
            self.pending.to_string(),
            self.due.to_string(),
            maybe_when(self.oldest_due, wide, now),
            self.failed.to_string(),
            self.open_failed.to_string(),
        ]
    }
}

/// Writes `stats` in `format`; a table has a row per type and, as the last one, the total under the type `*`.
pub fn stats(out: &mut (dyn Write + Send), format: Format, stats: &StatsView) -> anyhow::Result<()> {
    if matches!(format, Format::Json | Format::Yaml) {
        return structured(out, format, stats);
    }
    let (wide, now) = (format == Format::Wide, Utc::now());
    let mut rows: Vec<_> = stats.types.iter().map(|of_type| of_type.cells(wide, now)).collect();
    rows.push(vec![
        "*".into(),
        stats.actors.to_string(),
        stats.paused.to_string(),
        stats.running.to_string(),
        stats.pending.to_string(),
        stats.due.to_string(),
        maybe_when(stats.oldest_due, wide, now),
        stats.failed.to_string(),
        stats.open_failed.to_string(),
    ]);
    out.write_all(table(&TypeStatsView::headers(wide), &rows).as_bytes())?;
    Ok(())
}

/// One row per projection, with its versions and the age of each in the same order.
impl Columns for StoredProjectionView {
    fn headers(_: bool) -> Vec<&'static str> {
        vec!["NAME", "VERSIONS", "CREATED"]
    }
    fn cells(&self, wide: bool, now: Timestamp) -> Vec<String> {
        let version = |v: &StoredProjectionVersionView| match v.complete {
            true => v.version.to_string(),
            false => format!("{} (incomplete)", v.version),
        };
        vec![
            self.name.clone(),
            self.versions.iter().map(version).collect::<Vec<_>>().join(", "),
            self.versions.iter().map(|v| when(v.created_at, wide, now)).collect::<Vec<_>>().join(", "),
        ]
    }
}

impl Columns for ProjectionView {
    fn headers(_: bool) -> Vec<&'static str> {
        vec!["NAME", "VERSION", "STATE", "BEHIND", "FAILING"]
    }
    fn cells(&self, _: bool, _: Timestamp) -> Vec<String> {
        vec![
            self.name.clone(),
            self.version.to_string(),
            self.state.clone(),
            self.behind.to_string(),
            self.failing.count.to_string(),
        ]
    }
}

/// A row as one line of JSON, a [`json_cell`].
impl Columns for ProjectedRowView {
    fn headers(_: bool) -> Vec<&'static str> {
        vec!["SOURCE", "KEY", "ORD", "ROW"]
    }
    fn cells(&self, _: bool, _: Timestamp) -> Vec<String> {
        vec![self.source.to_string(), self.key.clone(), self.ord.to_string(), json_cell(&self.row)]
    }
}

/// The wire name of a unit enum value, e.g. `pending` or `alive`.
pub(crate) fn wire(value: &impl Serialize) -> String {
    serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone};

    use super::*;

    fn now() -> Timestamp {
        Utc.with_ymd_and_hms(2026, 11, 10, 12, 0, 0).unwrap()
    }

    #[test]
    fn ages_are_short_and_say_when_they_are_ahead() {
        let cases =
            [(0, "0s"), (59, "59s"), (60, "1m"), (3599, "59m"), (3600, "1h"), (47 * 3600, "47h"), (2 * 86_400, "2d")];
        for (seconds, expected) in cases {
            assert_eq!(age(now() - Duration::seconds(seconds), now()), expected, "{seconds}s ago");
        }
        assert_eq!(age(now() + Duration::seconds(90), now()), "in 1m");
    }

    #[test]
    fn a_table_aligns_columns_without_trailing_spaces() {
        let rows = vec![vec!["account/acme:7".to_owned(), "account".to_owned(), "acme:7".to_owned()]];
        let text = table(&ActorAddress::headers(false), &rows);
        assert_eq!(text, "ADDRESS         TYPE     KEY\naccount/acme:7  account  acme:7\n");
    }

    /// Any cell: the escape happens in the table, not in the view that fills it.
    #[test]
    fn a_table_escapes_control_characters_in_every_cell_and_aligns_what_it_shows() {
        let rows = vec![vec!["m\u{1b}[2J\nx".to_owned(), "a".to_owned()], vec!["m2".to_owned(), "b\r".to_owned()]];
        assert_eq!(table(&["ID", "TO"], &rows), "ID             TO\nm\\u{1b}[2J\\nx  a\nm2             b\\r\n");
    }

    #[test]
    fn views_fill_one_cell_per_header() {
        let address = ActorAddress::parse("account/acme:7").unwrap();
        let actor = ActorView {
            address: address.clone(),
            type_name: "account".into(),
            state: serde_json::json!({"balance": 5}),
            version: 2,
            created_at: now() - Duration::minutes(3),
            paused: false,
            parent: Some(ActorAddress::parse("tenant/acme").unwrap()),
            pinned_to: Some(cicada::store::NodeId::new("host-a").unwrap()),
            labels: [("repo".to_owned(), "monorepo".to_owned())].into(),
            last_turn_at: None,
        };
        assert_eq!(actor.cells(false, now()), ["account/acme:7", "2", "false", "3m"]);
        for wide in [false, true] {
            assert_eq!(ActorView::headers(wide).len(), actor.cells(wide, now()).len());
        }
        assert_eq!(actor.cells(true, now())[3], "2026-11-10T11:57:00Z");
        assert_eq!(ActorView::headers(true)[4], "PARENT");
        assert_eq!(actor.cells(true, now())[4], "tenant/acme");
        assert_eq!((ActorView::headers(true)[5], actor.cells(true, now())[5].as_str()), ("PINNED-TO", "host-a"));
        let independent = ActorView { parent: None, pinned_to: None, ..actor.clone() };
        assert_eq!(independent.cells(true, now())[4], "-");
        assert_eq!(independent.cells(true, now())[5], "-");
        assert_eq!(address.cells(false, now()), ["account/acme:7", "account", "acme:7"]);
    }

    /// Requirement: Versions on the HTTP API. `get types` shows a type's version, with its base version when it has
    /// one (ADR 0100), and whether it is paused.
    #[test]
    fn a_type_shows_its_version_and_its_base_version_when_it_has_one() {
        let messages = [("Add".to_owned(), serde_json::json!({})), ("Run".to_owned(), serde_json::json!({}))];
        let view = |version, base_version| TypeView {
            name: "billing.invoice".into(),
            hash: "sha256:h".into(),
            state: serde_json::json!({}),
            messages: messages.clone().into(),
            version,
            base_version,
            create_on_send: None,
            paused: base_version > 0,
        };
        assert_eq!(TypeView::headers(false), ["NAME", "VERSION", "PAUSED", "MESSAGES"]);
        assert_eq!(view(1, 0).cells(false, now()), ["billing.invoice", "1", "false", "2"]);
        assert_eq!(view(2, 0).cells(false, now()), ["billing.invoice", "2", "false", "2"]);
        assert_eq!(view(2, 1).cells(true, now()), ["billing.invoice", "2+1", "true", "Add,Run", "sha256:h"]);
        assert_eq!(TypeView::headers(true), ["NAME", "VERSION", "PAUSED", "MESSAGES", "HASH"]);
    }

    /// A node of a newer server with details, and the same node as an older server serves it.
    pub(crate) fn nodes(now: Timestamp) -> (NodeView, NodeView) {
        let node = NodeView {
            id: cicada::store::NodeId::new("n1").unwrap(),
            hosted: vec!["account".into(), "ledger".into()],
            started_at: now - Duration::hours(2),
            last_seen: now - Duration::seconds(4),
            status: cicada::runtime::NodeHealth::Alive,
            running_turns: 3,
            hostname: Some("web-1.östra".into()),
            cicada_version: Some("0.19.0".into()),
            label: Some(" billing\n2.4\t\r\u{7}\u{9b} 🦀".into()),
            settings: Some(cicada::ActorSystem::builder(cicada::Store::memory()).build().settings()),
        };
        let old = NodeView { hostname: None, cicada_version: None, label: None, settings: None, ..node.clone() };
        (node, old)
    }

    /// Scenarios: Node list and detail output; Control characters in display metadata.
    #[test]
    fn a_node_shows_its_host_name_and_wide_its_version_and_label() {
        let (node, old) = nodes(now());
        assert_eq!(NodeView::headers(false), ["ID", "HOSTNAME", "STATUS", "TURNS", "LAST-SEEN", "AGE"]);
        assert_eq!(node.cells(false, now()), ["n1", "web-1.östra", "alive", "3", "4s", "2h"]);
        assert_eq!(old.cells(false, now()), ["n1", "-", "alive", "3", "4s", "2h"]);
        let wide = NodeView::headers(true);
        assert_eq!(wide[..6], NodeView::headers(false)[..], "the wide columns start with the narrow ones");
        assert_eq!(wide[6..], ["HOSTED", "VERSION", "LABEL", "CONCURRENCY", "MAX-LOST-CLAIMS"]);
        let cells = node.cells(true, now());
        assert_eq!(cells[6..], ["account,ledger", "0.19.0", " billing\n2.4\t\r\u{7}\u{9b} 🦀", "16", "5"]);
        assert_eq!(old.cells(true, now())[6..], ["account,ledger", "-", "-", "-", "-"]);
        let detail = NodeDetailView { node: node.clone(), turns: vec![] };
        assert_eq!(NodeDetailView::headers(true), wide);
        assert_eq!(detail.cells(true, now()), cells);

        // A table row stays one line; JSON keeps the text and leaves out what is absent.
        let mut out = Vec::new();
        list(&mut out, Format::Wide, &[node.clone(), old.clone()]).unwrap();
        let table = String::from_utf8(out).unwrap();
        assert_eq!(table.lines().count(), 3);
        assert!(table.contains("  billing\\n2.4\\t\\r\\u{7}\\u{9b} 🦀  16 "), "{table}");
        let json = serde_json::to_value(&node).unwrap();
        assert_eq!(json["label"], " billing\n2.4\t\r\u{7}\u{9b} 🦀");
        assert_eq!((json["hostname"].as_str(), json["cicadaVersion"].as_str()), (Some("web-1.östra"), Some("0.19.0")));
        let json = serde_json::to_value(&old).unwrap();
        assert!(["hostname", "cicadaVersion", "label", "settings"].iter().all(|f| json.get(f).is_none()), "{json}");
    }

    #[test]
    fn a_node_without_a_claim_limit_shows_it_as_off() {
        let (mut node, _) = nodes(now());
        let settings = node.settings.as_mut().unwrap();
        settings.max_lost_claims = None;
        let table = settings_table(settings);
        assert!(table.lines().any(|line| line.split_whitespace().eq(["maxLostClaims", "off"])), "{table}");
        assert_eq!(node.cells(true, now()).last().unwrap(), "off");
    }

    #[test]
    fn a_cell_escapes_control_characters_and_keeps_printable_unicode() {
        assert_eq!(escaped("a\nb\rc\td\u{0}e\u{1b}f\u{7f}g"), "a\\nb\\rc\\td\\u{0}e\\u{1b}f\\u{7f}g");
        let turned = "a\u{200e}\u{200f}\u{202a}\u{202e}b\u{2066}\u{2069}";
        assert_eq!(escaped(turned), "a\\u{200e}\\u{200f}\\u{202a}\\u{202e}b\\u{2066}\\u{2069}");
        assert_eq!(json_cell(&Value::from("a\u{202e}b")), r#""a\u202eb""#);
        assert_eq!(escaped("Zürich 東京 🦀 \\n"), "Zürich 東京 🦀 \\n", "a backslash is not a control character");
    }

    #[test]
    fn a_line_of_a_program_keeps_its_tabs_and_colours_alone() {
        let kept = "a\tb \u{1b}[1;32mgreen\u{1b}[0m \u{1b}[38:2:1:2:3mrgb\u{1b}[m Zürich 🦀";
        assert_eq!(escaped_program(kept), kept);
        for (text, shown) in [
            ("\u{1b}[2Jx", "\\u{1b}[2Jx"),
            ("\u{1b}]0;title\u{7}", "\\u{1b}]0;title\\u{7}"),
            ("\u{1b}[?25m", "\\u{1b}[?25m"),
            ("\u{1b}[31\u{1b}[32m", "\\u{1b}[31\u{1b}[32m"),
            ("\u{1b}[31é", "\\u{1b}[31é"),
            ("50%\r100%\u{8}\u{9b}2J", "50%\\r100%\\u{8}\\u{9b}2J"),
            ("end\u{1b}", "end\\u{1b}"),
            ("end\u{1b}[", "end\\u{1b}["),
        ] {
            assert_eq!(escaped_program(text), shown);
        }
    }

    /// `projection-api`, code reviews 1 and 2: the ROW column escapes DEL and the C1 controls, which JSON leaves as
    /// they are, as JSON escapes, so that the cell stays JSON; the table escapes them in the KEY column as in any cell.
    #[test]
    fn a_projected_row_escapes_del_and_the_c1_controls_in_its_key_and_row() {
        let note = "a\u{7f}b\u{9b}c\u{85}\nd";
        let row = ProjectedRowView {
            source: ActorAddress::parse("account/b:1").unwrap(),
            key: "k\u{7f}\u{9b}".into(),
            ord: 1,
            row: serde_json::json!({"note": note}),
        };
        let cells = row.cells(false, now());
        assert_eq!(cells[3], "{\"note\":\"a\\u007fb\\u009bc\\u0085\\nd\"}");
        let table = table(&ProjectedRowView::headers(false), std::slice::from_ref(&cells));
        assert!(table.contains("  k\\u{7f}\\u{9b}  ") && table.contains(&cells[3]), "{table}");
        assert!(!table.chars().any(|c| c.is_control() && c != '\n'), "{table:?}");
        let read: Value = serde_json::from_str(&cells[3]).expect("the cell is JSON");
        assert_eq!(read["note"], note);
    }

    /// `projection-api`, code review 1: the STATE column of the wide actor listing escapes DEL and the C1 controls as
    /// the ROW column does.
    #[test]
    fn the_state_column_escapes_del_and_the_c1_controls_as_json() {
        let actor = ActorView {
            address: ActorAddress::parse("account/acme").unwrap(),
            type_name: "account".into(),
            state: serde_json::json!({"note": "a\u{7f}b\u{9b}\tc"}),
            version: 1,
            created_at: now(),
            paused: false,
            parent: None,
            pinned_to: None,
            labels: Default::default(),
            last_turn_at: None,
        };
        let state = &actor.cells(true, now())[6];
        assert_eq!(state, "{\"note\":\"a\\u007fb\\u009b\\tc\"}");
        assert!(!state.chars().any(char::is_control), "{state}");
    }

    #[test]
    fn long_errors_are_cut_unless_wide() {
        let long = "x".repeat(80) + "\nsecond line";
        assert_eq!(brief(Some(&long), false).chars().count(), 61);
        assert_eq!(brief(Some(&long), true), "x".repeat(80));
        assert_eq!(brief(None, false), "-");
    }
}
