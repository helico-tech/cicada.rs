//! The agent event: what an agent program does, as one typed JSON object per event.

use chrono::{DateTime, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::HarnessError;

/// One event of a run: a number, a time, the ids of its item and parent, and its kind with the kind's fields.
///
/// It encodes as one JSON object with the kind as a tag and its fields beside it; `item` and `parent` only when they
/// have a value:
///
/// ```
/// use cicada_sandbox::{AgentEvent, EventBody};
///
/// let json = r#"{"seq":4,"time":"2026-12-12T10:00:01.250Z","kind":"toolCall","name":"Read",
///     "input":{"file_path":"/work/a.rs"},"item":"toolu_01"}"#;
/// let event: AgentEvent = serde_json::from_str(json).unwrap();
/// assert_eq!(event.item.as_deref(), Some("toolu_01"));
/// assert!(matches!(event.body, EventBody::ToolCall { ref name, .. } if name == "Read"));
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentEvent {
    /// The event's number in its run: from 1, one higher each time. A stored transcript has gaps where the `delta`s
    /// were, as they are never stored.
    pub seq: u64,
    /// When the harness read the event; encoded as RFC 3339 in UTC with milliseconds.
    #[serde(with = "millis")]
    pub time: DateTime<Utc>,
    /// The kind and its fields.
    #[serde(flatten)]
    pub body: EventBody,
    /// The id of what the event is about: a message id, or a tool use id for `toolCall` and `toolResult`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// The item of the subagent call the event runs inside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Whether the event's long fields were cut to fit a line of the runner's stdout: `text`, and `input` and
    /// `output`, which then hold the start of their JSON text as a string. Written only when true; the event is
    /// whole, with the same `seq`, in the run's `transcript.jsonl`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// The kind of an [`AgentEvent`] and its fields, tagged `kind` in JSON.
///
/// A kind this version does not know decodes as [`EventBody::Unknown`] and encodes back as it came, so an older
/// reader keeps and serves the events of a newer agent image. So does a known kind whose fields do not match this
/// version: a value it does not know (a new `role`, `stream` or `of`), a field of another type, or a missing field.
/// Such an event is kept, not refused, as a newer image may write it; only a `delta` is never stored, also when it
/// decodes as unknown ([`EventBody::is_stored`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[non_exhaustive]
pub enum EventBody {
    /// The agent program has started.
    Started {
        /// The harness's name, such as `claudeCode` or `command`.
        program: String,
    },
    /// A whole message; its item is the message id.
    Message {
        /// Who wrote it.
        role: Role,
        /// Its text.
        text: String,
    },
    /// A whole thought of the model; its item is the message id.
    Thought {
        /// Its text.
        text: String,
    },
    /// A call of a tool; its item is the tool use id.
    ToolCall {
        /// The tool's name.
        name: String,
        /// Its input, as the program gave it.
        input: Value,
    },
    /// The result of a tool call; its item is the tool use id of the call.
    ToolResult {
        /// The output as the program gave it: a string or a list of blocks.
        output: Value,
        /// Whether the tool failed.
        is_error: bool,
    },
    /// A line of output that is not otherwise an event.
    Progress {
        /// The line, without its line end.
        text: String,
        /// The stream it came from.
        stream: Stream,
    },
    /// The run's usage so far.
    Usage(Usage),
    /// A piece of a message or thought as the model writes it; live only, never stored.
    Delta {
        /// The piece of text.
        text: String,
        /// What it is a piece of.
        of: DeltaOf,
    },
    /// The program has exited; always the last event of a run.
    Ended {
        /// The program's exit code; none when a signal ended it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        /// Why it ended, as the program says, such as `success` or `error_max_turns`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        /// The program's session id, to continue the run later.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        /// The model the program used.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    /// A kind this version does not know, or a known kind whose fields do not match this version, kept as it came.
    #[serde(untagged)]
    Unknown {
        /// The kind's name.
        kind: String,
        /// Its other fields.
        #[serde(flatten)]
        fields: Map<String, Value>,
    },
}

impl EventBody {
    /// Whether a transcript stores events of this kind: every kind but `delta`, also a `delta` whose fields this
    /// version does not know.
    pub fn is_stored(&self) -> bool {
        match self {
            EventBody::Delta { .. } => false,
            EventBody::Unknown { kind, .. } => kind != "delta",
            _ => true,
        }
    }
}

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// The model.
    Assistant,
    /// The user, or the program on the user's behalf.
    User,
}

/// The output stream of a `progress` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stream {
    /// Standard output.
    Out,
    /// Standard error.
    Err,
}

/// What a `delta` is a piece of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeltaOf {
    /// A message.
    Message,
    /// A thought.
    Thought,
}

/// A run's usage: totals so far, not per call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// Input tokens that were not read from or written to the cache.
    pub input_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Input tokens read from the cache.
    pub cache_read_tokens: u64,
    /// Input tokens written to the cache.
    pub cache_write_tokens: u64,
    /// The cost in US dollars, only when the program reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

/// An event without its number and time, as a harness emits it; a [`Sequence`] stamps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    /// The id of what the event is about.
    pub item: Option<String>,
    /// The item of the subagent call the event runs inside.
    pub parent: Option<String>,
    /// The kind and its fields.
    pub body: EventBody,
}

impl Draft {
    /// A draft of this kind, without an item or parent.
    pub fn new(body: EventBody) -> Self {
        Draft { item: None, parent: None, body }
    }

    /// Sets the item.
    pub fn item(mut self, item: impl Into<String>) -> Self {
        self.item = Some(item.into());
        self
    }

    /// Sets the parent, or clears it with `None`.
    pub fn parent(mut self, parent: Option<String>) -> Self {
        self.parent = parent;
        self
    }
}

/// Numbers a run's drafts: `seq` from 1, one higher each time, and the time it stamps them, to the millisecond.
#[derive(Debug, Clone)]
pub struct Sequence {
    next: u64,
}

impl Sequence {
    /// A sequence whose first event gets `seq` 1.
    pub fn new() -> Self {
        Sequence { next: 1 }
    }

    /// Stamps a draft with the next number and the time now.
    pub fn stamp(&mut self, draft: Draft) -> AgentEvent {
        let seq = self.next;
        self.next += 1;
        let time = Utc::now().trunc_subsecs(3);
        AgentEvent { seq, time, body: draft.body, item: draft.item, parent: draft.parent, cut: false }
    }
}

impl Default for Sequence {
    fn default() -> Self {
        Sequence::new()
    }
}

/// Where a harness sends its events as they happen. A sink numbers them with a [`Sequence`].
pub trait EventSink: Send {
    /// Takes one event. An error stops the run: the harness kills its program and returns the error.
    fn emit(&mut self, draft: Draft) -> Result<(), HarnessError>;
}

/// A sink that keeps the stamped events in memory, for tests.
#[derive(Debug, Clone, Default)]
pub struct Recorder {
    sequence: Sequence,
    events: Vec<AgentEvent>,
}

impl Recorder {
    /// An empty recorder.
    pub fn new() -> Self {
        Recorder::default()
    }

    /// The events so far, in the order emitted.
    pub fn events(&self) -> &[AgentEvent] {
        &self.events
    }

    /// The events, taken out of the recorder.
    pub fn into_events(self) -> Vec<AgentEvent> {
        self.events
    }
}

impl EventSink for Recorder {
    fn emit(&mut self, draft: Draft) -> Result<(), HarnessError> {
        self.events.push(self.sequence.stamp(draft));
        Ok(())
    }
}

/// The event's time as RFC 3339 in UTC with milliseconds, such as `2026-12-12T10:00:01.250Z`.
mod millis {
    use chrono::{DateTime, SecondsFormat, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(time: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&time.to_rfc3339_opts(SecondsFormat::Millis, true))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<DateTime<Utc>, D::Error> {
        let text = String::deserialize(deserializer)?;
        DateTime::parse_from_rfc3339(&text).map(|time| time.with_timezone(&Utc)).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The kinds [`EventBody`] knows.
    const KINDS: [&str; 9] =
        ["started", "message", "thought", "toolCall", "toolResult", "progress", "usage", "delta", "ended"];

    fn event(body: EventBody) -> AgentEvent {
        AgentEvent {
            seq: 4,
            time: "2026-12-12T10:00:01.250Z".parse().unwrap(),
            body,
            item: Some("toolu_01".into()),
            parent: None,
            cut: false,
        }
    }

    fn round_trip(event: &AgentEvent) -> Value {
        let json = serde_json::to_value(event).unwrap();
        let back: AgentEvent = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(&back, event, "{json}");
        json
    }

    #[test]
    fn a_tool_call_round_trips() {
        let event = event(EventBody::ToolCall { name: "Read".into(), input: json!({"file_path": "/work/a.rs"}) });
        let json = round_trip(&event);
        assert_eq!(
            json,
            json!({"seq": 4, "time": "2026-12-12T10:00:01.250Z", "kind": "toolCall", "item": "toolu_01",
                "name": "Read", "input": {"file_path": "/work/a.rs"}})
        );
    }

    #[test]
    fn every_kind_round_trips() {
        let usage = Usage {
            input_tokens: 4,
            output_tokens: 102,
            cache_read_tokens: 31880,
            cache_write_tokens: 7983,
            cost_usd: None,
        };
        let bodies = [
            (EventBody::Started { program: "claudeCode".into() }, json!({"program": "claudeCode"})),
            (
                EventBody::Message { role: Role::Assistant, text: "hi".into() },
                json!({"role": "assistant", "text": "hi"}),
            ),
            (EventBody::Message { role: Role::User, text: "go".into() }, json!({"role": "user", "text": "go"})),
            (EventBody::Thought { text: "hmm".into() }, json!({"text": "hmm"})),
            (
                EventBody::ToolResult { output: json!([{"type": "text", "text": "ok"}]), is_error: true },
                json!({"output": [{"type": "text", "text": "ok"}], "isError": true}),
            ),
            (
                EventBody::Progress { text: "bad flag".into(), stream: Stream::Err },
                json!({"text": "bad flag", "stream": "err"}),
            ),
            (
                EventBody::Usage(usage.clone()),
                json!({"inputTokens": 4, "outputTokens": 102, "cacheReadTokens": 31880, "cacheWriteTokens": 7983}),
            ),
            (
                EventBody::Usage(Usage { cost_usd: Some(0.0019668), ..usage }),
                json!({"inputTokens": 4, "outputTokens": 102, "cacheReadTokens": 31880, "cacheWriteTokens": 7983,
                    "costUsd": 0.0019668}),
            ),
            (EventBody::Delta { text: "The".into(), of: DeltaOf::Thought }, json!({"text": "The", "of": "thought"})),
            (EventBody::Ended { exit_code: Some(1), reason: None, session: None, model: None }, json!({"exitCode": 1})),
            (
                EventBody::Ended {
                    exit_code: Some(0),
                    reason: Some("success".into()),
                    session: Some("s1".into()),
                    model: Some("m1".into()),
                },
                json!({"exitCode": 0, "reason": "success", "session": "s1", "model": "m1"}),
            ),
        ];
        for (body, fields) in bodies {
            let mut event = event(body);
            event.item = None;
            event.parent = Some("toolu_09".into());
            let json = round_trip(&event);
            let Value::Object(mut json) = json else { panic!("not an object") };
            let kind = json.remove("kind").unwrap();
            assert!(KINDS.contains(&kind.as_str().unwrap()), "{kind}");
            for key in ["seq", "time", "parent"] {
                json.remove(key).unwrap();
            }
            assert_eq!(Value::Object(json), fields, "{kind}");
        }
    }

    #[test]
    fn an_unknown_kind_is_kept_as_it_came() {
        let json = json!({"seq": 7, "time": "2026-12-12T10:00:02.000Z", "kind": "plan",
            "entries": [{"content": "read", "status": "pending"}], "item": "p1"});
        let event: AgentEvent = serde_json::from_value(json.clone()).unwrap();
        let EventBody::Unknown { kind, fields } = &event.body else { panic!("{:?}", event.body) };
        assert_eq!(kind, "plan");
        assert_eq!(fields.get("entries"), Some(&json!([{"content": "read", "status": "pending"}])));
        assert_eq!(event.item.as_deref(), Some("p1"));
        assert!(event.body.is_stored());
        assert_eq!(serde_json::to_value(&event).unwrap(), json);
    }

    #[test]
    fn a_known_kind_with_fields_this_version_does_not_know_is_kept_as_it_came() {
        let newer = [
            json!({"seq": 1, "time": "2026-12-12T10:00:02.000Z", "kind": "message", "role": "system", "text": "hi"}),
            json!({"seq": 2, "time": "2026-12-12T10:00:02.000Z", "kind": "progress", "text": "a", "stream": "log"}),
            json!({"seq": 3, "time": "2026-12-12T10:00:02.000Z", "kind": "toolCall", "input": {}}),
        ];
        for json in newer {
            let event: AgentEvent = serde_json::from_value(json.clone()).unwrap();
            assert!(matches!(event.body, EventBody::Unknown { .. }), "{json}");
            assert!(event.body.is_stored());
            assert_eq!(serde_json::to_value(&event).unwrap(), json);
        }
    }

    #[test]
    fn a_delta_this_version_does_not_know_is_not_stored() {
        let json = json!({"seq": 1, "time": "2026-12-12T10:00:02.000Z", "kind": "delta", "text": "a", "of": "plan"});
        let event: AgentEvent = serde_json::from_value(json).unwrap();
        assert!(matches!(event.body, EventBody::Unknown { ref kind, .. } if kind == "delta"));
        assert!(!event.body.is_stored());
    }

    #[test]
    fn only_a_delta_is_not_stored() {
        assert!(!EventBody::Delta { text: "a".into(), of: DeltaOf::Message }.is_stored());
        assert!(EventBody::Thought { text: "a".into() }.is_stored());
        assert!(EventBody::Ended { exit_code: None, reason: None, session: None, model: None }.is_stored());
    }

    #[test]
    fn a_recorder_numbers_from_one_in_order() {
        let mut recorder = Recorder::new();
        for n in 0..5 {
            recorder.emit(Draft::new(EventBody::Thought { text: n.to_string() }).item(format!("m{n}"))).unwrap();
        }
        let events = recorder.into_events();
        assert_eq!(events.iter().map(|event| event.seq).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
        for (n, event) in events.iter().enumerate() {
            assert_eq!(event.body, EventBody::Thought { text: n.to_string() });
            assert_eq!(event.item, Some(format!("m{n}")));
            assert_eq!(event.time.timestamp_subsec_nanos() % 1_000_000, 0, "milliseconds only");
        }
        assert!(events.windows(2).all(|pair| pair[0].time <= pair[1].time));
    }

    #[test]
    fn a_stamped_event_round_trips_through_json() {
        let event = Sequence::new().stamp(Draft::new(EventBody::Started { program: "command".into() }));
        assert_eq!(serde_json::from_value::<AgentEvent>(serde_json::to_value(&event).unwrap()).unwrap(), event);
    }
}
