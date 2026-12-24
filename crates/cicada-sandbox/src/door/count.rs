//! What the door counts: each answer's `usage` as it comes, how an exchange ended, and the ledger of the run, from
//! which the budget is checked and `usage.json` written.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value};

use super::MAX_BODY;
use super::usage::{DoorUsage, ModelUsage, Rates};

/// The counters of a `usage` in the order [`Counters`] keeps them.
const INPUT: usize = 0;
const OUTPUT: usize = 1;
const CACHE_WRITE: usize = 2;
const CACHE_WRITE_5M: usize = 3;
const CACHE_WRITE_1H: usize = 4;
const CACHE_READ: usize = 5;

/// The usage counters of one answer, each the last value seen: input, output, cache write (all of it, and its 5-minute
/// and 1-hour parts) and cache read tokens, and the server-tool requests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counters {
    tokens: [Option<u64>; 6],
    server_tools: Option<u64>,
}

impl Counters {
    /// Reads a `usage` object: each counter it has replaces the last; with `iterations`, the token counters are their
    /// entries' sums. The server-tool requests are the sum of `server_tool_use`'s counts.
    pub(super) fn read(&mut self, usage: &Value) {
        let Some(usage) = usage.as_object() else { return };
        match usage.get("iterations").and_then(Value::as_array) {
            Some(iterations) if !iterations.is_empty() => {
                let mut sums = [None; 6];
                for entry in iterations.iter().filter_map(Value::as_object) {
                    for (sum, value) in sums.iter_mut().zip(fields(entry)) {
                        if let Some(value) = value {
                            *sum = Some(sum.unwrap_or(0u64).saturating_add(value));
                        }
                    }
                }
                self.replace(sums);
            }
            _ => self.replace(fields(usage)),
        }
        if let Some(tools) = usage.get("server_tool_use").and_then(Value::as_object) {
            let requests = tools.values().filter_map(|value| count(Some(value)));
            self.server_tools = Some(requests.fold(0, u64::saturating_add));
        }
    }

    fn replace(&mut self, values: [Option<u64>; 6]) {
        for (counter, value) in self.tokens.iter_mut().zip(values) {
            if value.is_some() {
                *counter = value;
            }
        }
    }

    /// Whether an input counter came.
    fn saw_input(&self) -> bool {
        [INPUT, CACHE_WRITE, CACHE_WRITE_5M, CACHE_WRITE_1H, CACHE_READ].iter().any(|&at| self.tokens[at].is_some())
    }

    /// The tokens counted: a cache write the usage does not split goes to the 1-hour counter.
    pub(super) fn usage(&self) -> ModelUsage {
        let [input, output, write, write_5m, write_1h, read] = self.tokens.map(|value| value.unwrap_or(0));
        let unsplit = write.saturating_sub(write_5m.saturating_add(write_1h));
        ModelUsage {
            input_tokens: input,
            output_tokens: output,
            cache_write_5m_tokens: write_5m,
            cache_write_1h_tokens: write_1h.saturating_add(unsplit),
            cache_read_tokens: read,
            server_tool_requests: self.server_tools.unwrap_or(0),
            ..ModelUsage::default()
        }
    }

    /// The input counters alone: what an answer under way has cost so far, at the least.
    fn input(&self) -> ModelUsage {
        ModelUsage { output_tokens: 0, server_tool_requests: 0, ..self.usage() }
    }

    /// A cut answer: `max_tokens` of output, at most `context_tokens`, and the last input counters, or, when none
    /// came, `context_tokens` as 1-hour cache writes, the highest input rate.
    fn cut(&self, max_tokens: u64, context_tokens: u64) -> ModelUsage {
        let mut usage = if self.saw_input() {
            self.usage()
        } else {
            ModelUsage {
                cache_write_1h_tokens: context_tokens,
                server_tool_requests: self.server_tools.unwrap_or(0),
                ..ModelUsage::default()
            }
        };
        usage.output_tokens = max_tokens.min(context_tokens);
        usage
    }
}

/// The bytes of a body that make one input token of a request that starts, about what text takes.
const BYTES_PER_TOKEN: usize = 4;

/// The input tokens a request starts at, before its answer reports them: one per [`BYTES_PER_TOKEN`] bytes of its
/// encoded `body`, `length` bytes long. Inline base64 data is left out: the API counts an image or a document by its
/// size in pixels or pages, far below its bytes.
pub(super) fn start_tokens(length: usize, body: &Map<String, Value>) -> u64 {
    let data: usize = body.values().map(inline_data).sum();
    length.saturating_sub(data).div_ceil(BYTES_PER_TOKEN) as u64
}

/// The bytes of the base64 sources in `value`, at any depth, which the parser bounds.
fn inline_data(value: &Value) -> usize {
    match value {
        Value::Array(values) => values.iter().map(inline_data).sum(),
        Value::Object(object) => match (object.get("type").and_then(Value::as_str), object.get("data")) {
            (Some("base64"), Some(Value::String(data))) => data.len(),
            _ => object.values().map(inline_data).sum(),
        },
        _ => 0,
    }
}

/// The token counters of one `usage` object or `iterations` entry.
fn fields(usage: &Map<String, Value>) -> [Option<u64>; 6] {
    let split = usage.get("cache_creation").and_then(Value::as_object);
    let mut values = [None; 6];
    values[INPUT] = count(usage.get("input_tokens"));
    values[OUTPUT] = count(usage.get("output_tokens"));
    values[CACHE_WRITE] = count(usage.get("cache_creation_input_tokens"));
    values[CACHE_WRITE_5M] = split.and_then(|split| count(split.get("ephemeral_5m_input_tokens")));
    values[CACHE_WRITE_1H] = split.and_then(|split| count(split.get("ephemeral_1h_input_tokens")));
    values[CACHE_READ] = count(usage.get("cache_read_input_tokens"));
    values
}

/// A count: a whole number, or a positive number past `u64` rounded up and saturated.
fn count(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    value.as_u64().or_else(|| value.as_f64().filter(|number| *number > 0.0).map(|number| number.ceil() as u64))
}

/// The events of a Server-Sent Events stream, as its bytes come: the data of each, its lines joined.
#[derive(Debug, Default)]
pub(super) struct Sse {
    line: Vec<u8>,
    data: String,
    /// A line or an event over [`MAX_BODY`]: the stream is not read further.
    broken: bool,
}

impl Sse {
    /// Feeds `bytes`; answers the data of each event they end.
    pub(super) fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut events = Vec::new();
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.broken {
                break;
            }
            self.line.extend_from_slice(piece);
            if self.line.last() != Some(&b'\n') {
                self.broken = self.line.len() > MAX_BODY;
                continue;
            }
            let line = std::mem::take(&mut self.line);
            let line = line.strip_suffix(b"\n").unwrap_or(&line);
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() {
                if !self.data.is_empty() {
                    events.push(std::mem::take(&mut self.data));
                }
            } else if let Some(value) = line.strip_prefix(b"data:") {
                let value = value.strip_prefix(b" ").unwrap_or(value);
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(&String::from_utf8_lossy(value));
                self.broken = self.data.len() > MAX_BODY;
            }
        }
        events
    }
}

/// What a stream showed so far: its counters, and whether it began, stopped or failed.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Progress {
    pub(super) counters: Counters,
    started: bool,
    stopped: bool,
    error_before_start: bool,
    error_after_start: bool,
}

impl Progress {
    /// Reads one event's data: `message_start` and `message_delta` bring usage, `message_stop` ends the message, and
    /// `error` fails it. Answers whether it changed anything; events after the stop change nothing.
    pub(super) fn event(&mut self, data: &str) -> bool {
        if self.stopped {
            return false;
        }
        let Ok(event) = serde_json::from_str::<Value>(data) else { return false };
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                self.started = true;
                if let Some(usage) = event.pointer("/message/usage") {
                    self.counters.read(usage);
                }
            }
            Some("message_delta") => {
                if let Some(usage) = event.get("usage") {
                    self.counters.read(usage);
                }
            }
            Some("message_stop") => self.stopped = true,
            Some("error") if self.started => self.error_after_start = true,
            Some("error") => self.error_before_start = true,
            _ => return false,
        }
        true
    }
}

/// One exchange under way: what the request was, and what its answer showed so far.
#[derive(Debug, Clone)]
pub(super) struct Flight {
    /// The request's checked model.
    pub(super) model: String,
    /// The endpoint the request goes to.
    pub(super) endpoint: &'static str,
    /// A message request; token counting is never counted.
    pub(super) messages: bool,
    /// The request's `max_tokens`; 0 for token counting.
    pub(super) max_tokens: u64,
    /// The input tokens the request starts at ([`start_tokens`]).
    pub(super) input_tokens: u64,
    /// The log line's method, path and model.
    pub(super) line: String,
    /// The status the client got, or none yet.
    pub(super) answered: Option<u16>,
    /// The upstream's status, once its headers came.
    pub(super) status: Option<u16>,
    /// Whether the answer is a stream of events.
    pub(super) stream: bool,
    /// What a stream showed so far.
    pub(super) progress: Progress,
    /// A JSON body's usage, once read whole.
    pub(super) json: Option<Counters>,
}

/// How an exchange ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// The upstream could not be reached: nothing went out.
    Unreachable,
    /// The answer was read to its end.
    Complete,
    /// The exchange failed after the request went out, or was still under way when the door stopped.
    Failed,
}

/// What an ended exchange costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Free,
    Counted(ModelUsage),
    Cut(ModelUsage),
}

impl Flight {
    /// What the request counts while it is under way: the last input its answer reported, or, before that, the input
    /// it starts at, at most `context_tokens`. Its output is not known yet.
    fn under_way(&self, context_tokens: u64) -> ModelUsage {
        if self.progress.counters.saw_input() {
            self.progress.counters.input()
        } else {
            ModelUsage { input_tokens: self.input_tokens.min(context_tokens), ..ModelUsage::default() }
        }
    }

    /// Free when the upstream was not reached, for token counting, a status that is not 2xx and a stream's `error`
    /// before `message_start`; counted when a stream reached `message_stop` without an error, or a JSON body was read
    /// whole with its usage; else cut.
    fn outcome(&self, end: End, context_tokens: u64) -> Outcome {
        if !self.messages || end == End::Unreachable {
            return Outcome::Free;
        }
        if self.status.is_some_and(|status| !(200..300).contains(&status)) {
            return Outcome::Free;
        }
        let progress = &self.progress;
        if self.status.is_some() && self.stream && !progress.error_after_start {
            if progress.stopped {
                return Outcome::Counted(progress.counters.usage());
            }
            if progress.error_before_start && !progress.started {
                return Outcome::Free;
            }
        }
        if self.status.is_some()
            && !self.stream
            && end == End::Complete
            && let Some(counters) = self.json
        {
            return Outcome::Counted(counters.usage());
        }
        Outcome::Cut(progress.counters.cut(self.max_tokens, context_tokens))
    }
}

/// The run's account: the usage so far, the exchanges and tool calls under way, with the prices and the budget.
#[derive(Debug)]
pub(super) struct Ledger {
    /// What ended, and with [`with_under_way`](Ledger::with_under_way) what `usage.json` holds.
    pub(super) usage: DoorUsage,
    flights: HashMap<u64, Flight>,
    next: u64,
    /// The tool calls under way, by id: each one's `<server>/<tool>`.
    calls: HashMap<u64, String>,
    next_call: u64,
    rates: BTreeMap<String, Rates>,
    budget: u64,
}

impl Ledger {
    /// An empty account at `rates`, with `budget` nano-dollars to spend.
    pub(super) fn new(rates: BTreeMap<String, Rates>, budget: u64) -> Ledger {
        Ledger {
            usage: DoorUsage::new(),
            flights: HashMap::new(),
            next: 0,
            calls: HashMap::new(),
            next_call: 0,
            rates,
            budget,
        }
    }

    /// The usage with the requests under way in it: each one sent, and a message request at what it counts so far
    /// ([`Flight::under_way`]). A door that dies leaves this in its `usage.json`, so what it started stays counted.
    pub(super) fn with_under_way(&self) -> DoorUsage {
        let mut usage = self.usage.clone();
        for flight in self.flights.values() {
            usage.sent(flight.endpoint);
            if flight.messages
                && let Some(rates) = self.rates.get(&flight.model)
            {
                let mut under_way = flight.under_way(rates.context_tokens);
                under_way.cost_nano_usd = rates.cost(&under_way);
                usage.add(&flight.model, &under_way);
            }
        }
        usage
    }

    /// Whether the cost so far, of every counted answer and of each request under way, reached the budget.
    pub(super) fn budget_spent(&self) -> bool {
        self.with_under_way().cost_nano_usd >= self.budget
    }

    /// Counts a refusal of `rule`; one for the budget turns `budgetExceeded` true.
    pub(super) fn refuse(&mut self, rule: &str) {
        let count = self.usage.refusals.entry(rule.to_owned()).or_default();
        *count = count.saturating_add(1);
        if rule == "budget" {
            self.usage.budget_exceeded = true;
        }
    }

    /// Takes in an exchange that starts: its id.
    pub(super) fn start(&mut self, flight: Flight) -> u64 {
        self.next += 1;
        self.flights.insert(self.next, flight);
        self.next
    }

    /// The exchange `id`, while it is under way.
    pub(super) fn flight(&mut self, id: u64) -> Option<&mut Flight> {
        self.flights.get_mut(&id)
    }

    /// Puts what the stream of the exchange `id` showed so far in its account, while it is under way.
    pub(super) fn progress(&mut self, id: u64, progress: Progress) {
        if let Some(flight) = self.flight(id) {
            flight.progress = progress;
        }
    }

    /// Ends the exchange `id` and counts it by its answer, in place of what it counted under way, as a request sent
    /// upstream unless the upstream could not be reached: its log line, or none when it ended already.
    pub(super) fn settle(&mut self, id: u64, end: End) -> Option<String> {
        let flight = self.flights.remove(&id)?;
        if end != End::Unreachable {
            self.usage.sent(flight.endpoint);
        }
        let rates = self.rates.get(&flight.model).copied();
        let context_tokens = rates.map_or(0, |rates| rates.context_tokens);
        let answered = flight.answered.map_or_else(|| "-".to_owned(), |status| status.to_string());
        let (mut usage, cut) = match flight.outcome(end, context_tokens) {
            Outcome::Free => return Some(format!("{} {answered} free", flight.line)),
            Outcome::Counted(usage) => (usage, ""),
            Outcome::Cut(usage) => (usage, " cut"),
        };
        usage.cost_nano_usd = rates.map_or(0, |rates| rates.cost(&usage));
        self.usage.add(&flight.model, &usage);
        Some(format!(
            "{} {answered} in={} out={} cw5m={} cw1h={} cr={} tools={} nanoUsd={}{cut}",
            flight.line,
            usage.input_tokens,
            usage.output_tokens,
            usage.cache_write_5m_tokens,
            usage.cache_write_1h_tokens,
            usage.cache_read_tokens,
            usage.server_tool_requests,
            usage.cost_nano_usd,
        ))
    }

    /// Counts a tool call of `key`, `<server>/<tool>`, that starts: its id.
    pub(super) fn start_call(&mut self, key: &str) -> u64 {
        let usage = self.usage.mcp_mut().entry(key.to_owned()).or_default();
        usage.calls = usage.calls.saturating_add(1);
        self.next_call += 1;
        self.calls.insert(self.next_call, key.to_owned());
        self.next_call
    }

    /// Ends the tool call `id`, counted among its tool's errors when `error`; nothing when it ended already.
    pub(super) fn end_call(&mut self, id: u64, error: bool) {
        if let Some(key) = self.calls.remove(&id)
            && error
        {
            let usage = self.usage.mcp_mut().entry(key).or_default();
            usage.errors = usage.errors.saturating_add(1);
        }
    }

    /// Ends every tool call still under way as an error of the door's own, at the door's stop: their tools.
    pub(super) fn cut_calls(&mut self) -> Vec<String> {
        let mut ids: Vec<u64> = self.calls.keys().copied().collect();
        ids.sort_unstable();
        let keys: Vec<String> = ids.iter().filter_map(|id| self.calls.get(id).cloned()).collect();
        for id in ids {
            self.end_call(id, true);
        }
        keys
    }

    /// Ends every exchange still under way as failed, at the door's stop: their log lines.
    pub(super) fn settle_all(&mut self) -> Vec<String> {
        let mut ids: Vec<u64> = self.flights.keys().copied().collect();
        ids.sort_unstable();
        ids.into_iter().filter_map(|id| self.settle(id, End::Failed)).collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn counted(usages: &[Value]) -> ModelUsage {
        let mut counters = Counters::default();
        for usage in usages {
            counters.read(usage);
        }
        counters.usage()
    }

    #[test]
    fn each_counter_is_its_last_value() {
        let usage = counted(&[
            json!({"input_tokens": 100, "output_tokens": 1, "cache_read_input_tokens": 7}),
            json!({"output_tokens": 50}),
            json!({"input_tokens": 120, "output_tokens": 60}),
        ]);
        assert_eq!((usage.input_tokens, usage.output_tokens, usage.cache_read_tokens), (120, 60, 7));
    }

    #[test]
    fn iterations_are_summed_with_the_top_level_server_tools() {
        let usage = counted(&[json!({
            "input_tokens": 1, "output_tokens": 1,
            "server_tool_use": {"web_search_requests": 2, "web_fetch_requests": 1},
            "iterations": [
                {"input_tokens": 100, "output_tokens": 10, "cache_read_input_tokens": 5},
                {"input_tokens": 200, "output_tokens": 20, "cache_creation_input_tokens": 30},
            ],
        })]);
        assert_eq!((usage.input_tokens, usage.output_tokens), (300, 30));
        assert_eq!((usage.cache_read_tokens, usage.cache_write_1h_tokens), (5, 30));
        assert_eq!(usage.server_tool_requests, 3);
    }

    #[test]
    fn a_cache_write_not_split_is_priced_at_the_hour() {
        let split = counted(&[json!({"cache_creation_input_tokens": 100,
            "cache_creation": {"ephemeral_5m_input_tokens": 60, "ephemeral_1h_input_tokens": 30}})]);
        assert_eq!((split.cache_write_5m_tokens, split.cache_write_1h_tokens), (60, 40));
        let whole = counted(&[json!({"cache_creation_input_tokens": 100})]);
        assert_eq!((whole.cache_write_5m_tokens, whole.cache_write_1h_tokens), (0, 100));
    }

    #[test]
    fn a_cut_counts_max_tokens_and_the_last_input_or_the_context() {
        let mut counters = Counters::default();
        let blind = counters.cut(128_000, 200_000);
        assert_eq!((blind.cache_write_1h_tokens, blind.output_tokens, blind.input_tokens), (200_000, 128_000, 0));
        assert_eq!(counters.cut(u64::MAX, 200_000).output_tokens, 200_000);
        counters.read(&json!({"input_tokens": 1000, "output_tokens": 3}));
        let seen = counters.cut(4096, 200_000);
        assert_eq!((seen.input_tokens, seen.output_tokens, seen.cache_write_1h_tokens), (1000, 4096, 0));
    }

    #[test]
    fn huge_and_odd_counts_saturate_or_are_skipped() {
        let usage = counted(&[json!({"input_tokens": 1e30, "output_tokens": -4, "cache_read_input_tokens": "9"})]);
        assert_eq!((usage.input_tokens, usage.output_tokens, usage.cache_read_tokens), (u64::MAX, 0, 0));
        let sums = counted(&[json!({"iterations": [{"input_tokens": u64::MAX}, {"input_tokens": 5}]})]);
        assert_eq!(sums.input_tokens, u64::MAX);
    }

    #[test]
    fn events_are_read_across_pieces_and_line_ends() {
        let mut sse = Sse::default();
        assert!(sse.feed(b"event: message_start\r\ndata: {\"type\":").is_empty());
        assert_eq!(sse.feed(b"\"ping\"}\r\n\r\nevent: x\ndata: a\ndata: b\n\n"), ["{\"type\":\"ping\"}", "a\nb"]);
        assert_eq!(sse.feed(b"data:c\n\n"), ["c"]);
    }

    #[test]
    fn a_stream_counts_after_its_stop_and_an_early_error_is_free() {
        let mut progress = Progress::default();
        assert!(
            progress.event(r#"{"type":"message_start","message":{"usage":{"input_tokens":100,"output_tokens":1}}}"#)
        );
        assert!(!progress.event(r#"{"type":"content_block_delta"}"#));
        assert!(progress.event(r#"{"type":"message_delta","usage":{"output_tokens":50}}"#));
        assert!(progress.event(r#"{"type":"message_stop"}"#));
        let flight = |progress| Flight {
            model: "m".into(),
            endpoint: "/v1/messages",
            messages: true,
            max_tokens: 1024,
            input_tokens: 24,
            line: String::new(),
            answered: Some(200),
            status: Some(200),
            stream: true,
            progress,
            json: None,
        };
        let usage = ModelUsage { input_tokens: 100, output_tokens: 50, ..ModelUsage::default() };
        assert_eq!(flight(progress).outcome(End::Failed, 200_000), Outcome::Counted(usage));
        let mut early = Progress::default();
        early.event(r#"{"type":"error","error":{"type":"overloaded_error"}}"#);
        assert_eq!(flight(early).outcome(End::Complete, 200_000), Outcome::Free);
        let mut late = Progress::default();
        late.event(r#"{"type":"message_start","message":{"usage":{"input_tokens":100}}}"#);
        late.event(r#"{"type":"error","error":{"type":"overloaded_error"}}"#);
        let cut = ModelUsage { input_tokens: 100, output_tokens: 1024, ..ModelUsage::default() };
        assert_eq!(flight(late).outcome(End::Complete, 200_000), Outcome::Cut(cut));
    }
}
