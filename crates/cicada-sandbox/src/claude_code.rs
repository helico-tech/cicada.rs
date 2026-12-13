//! The [`ClaudeCode`] harness and its parser of Claude Code's `stream-json`.

use std::collections::HashMap;

use async_trait::async_trait;
use serde_json::Value;

use crate::harness::{Line, run_program};
use crate::{
    DeltaOf, Draft, Effort, EventBody, EventSink, Harness, HarnessEnd, HarnessError, Role, RunContext, Stream, Usage,
};

/// Runs Claude Code with `stream-json` output and the prompt on stdin, and maps its lines to events
/// ([`ClaudeCodeParser`]): `program -p --output-format stream-json --verbose --include-partial-messages`, plus
/// `--model`, `--max-turns` and `--effort` when set, then the extra arguments. Each stderr line is a `progress` line
/// of `err`.
///
/// ```
/// use cicada_sandbox::{ClaudeCode, Effort, Harness};
///
/// let harness =
///     ClaudeCode::new().model("haiku").max_turns(5).effort(Effort::High).arg("--setting-sources").arg("user");
/// assert_eq!(harness.name(), "claudeCode");
/// assert_eq!(harness.effort, Some(Effort::High));
/// assert_eq!(harness.program, "claude");
/// assert_eq!(harness.extra_args, ["--setting-sources", "user"]);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ClaudeCode {
    /// The program to run; `claude` by default.
    pub program: String,
    /// The model, as `--model` takes it.
    pub model: Option<String>,
    /// The most turns, as `--max-turns` takes it.
    pub max_turns: Option<u32>,
    /// The effort, as `--effort` takes it.
    pub effort: Option<Effort>,
    /// Arguments after the harness's own, such as `--setting-sources user`.
    pub extra_args: Vec<String>,
}

impl ClaudeCode {
    /// The harness for `claude` with its own default model and effort, and no turn limit.
    pub fn new() -> Self {
        ClaudeCode { program: "claude".into(), model: None, max_turns: None, effort: None, extra_args: Vec::new() }
    }

    /// Sets the program to run.
    pub fn program(mut self, program: impl Into<String>) -> Self {
        self.program = program.into();
        self
    }

    /// Sets the model.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// Sets the most turns.
    pub fn max_turns(mut self, max_turns: u32) -> Self {
        self.max_turns = Some(max_turns);
        self
    }

    /// Sets the effort.
    pub fn effort(mut self, effort: Effort) -> Self {
        self.effort = Some(effort);
        self
    }

    /// Adds an argument after the harness's own.
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.extra_args.push(arg.into());
        self
    }

    fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]
            .map(String::from)
            .into();
        if let Some(model) = &self.model {
            args.extend(["--model".into(), model.clone()]);
        }
        if let Some(max_turns) = self.max_turns {
            args.extend(["--max-turns".into(), max_turns.to_string()]);
        }
        if let Some(effort) = self.effort {
            args.extend(["--effort".into(), effort.as_str().into()]);
        }
        args.extend(self.extra_args.iter().cloned());
        args
    }
}

impl Default for ClaudeCode {
    fn default() -> Self {
        ClaudeCode::new()
    }
}

#[async_trait]
impl Harness for ClaudeCode {
    fn name(&self) -> &'static str {
        "claudeCode"
    }

    async fn run(&self, ctx: &RunContext, events: &mut dyn EventSink) -> Result<HarnessEnd, HarnessError> {
        let mut parser = ClaudeCodeParser::new();
        let exit_code = run_program(self.name(), &self.program, &self.args(), ctx, events, |line, events| match line {
            Line::Out(text) => parser.line(&text).into_iter().try_for_each(|draft| events.emit(draft)),
            Line::Err(text) => events.emit(Draft::new(EventBody::Progress { text, stream: Stream::Err })),
        })
        .await?;
        let end = parser.end(exit_code);
        events.emit(end.ended())?;
        Ok(end)
    }
}

/// Maps the stdout lines of Claude Code's `stream-json` to drafts, one line at a time, and keeps what `ended` needs.
///
/// - `system`/`init` gives no event, but keeps the session and model.
/// - Each block of an `assistant` line gives `message` (text), `thought` (thinking) or `toolCall` (tool use); the item
///   is the message id, or the tool use id for a call.
/// - Each `tool_result` block of a `user` line gives `toolResult` with the tool use id as item, and each text block a
///   `message` with role `user`.
/// - A text or thinking delta of a `stream_event` gives `delta`, with the message id of its `message_start` as item.
/// - `result` gives `usage`, the run's totals with its cost, and its subtype is the end's reason. The counts are the
///   sum over its `modelUsage`, which covers the side requests too, or its `usage` when that has no model.
/// - `parent_tool_use_id` becomes `parent`. A line of another type gives no event; a line that is not JSON gives
///   `progress` of `out`. An empty line gives nothing.
///
/// ```
/// use cicada_sandbox::{ClaudeCodeParser, EventBody};
///
/// let mut parser = ClaudeCodeParser::new();
/// let drafts = parser.line(r#"{"type":"assistant","message":{"id":"msg_1","content":[
///     {"type":"tool_use","id":"toolu_1","name":"Read","input":{"file_path":"/work/notes.txt"}}]}}"#);
/// assert_eq!(drafts[0].item.as_deref(), Some("toolu_1"));
/// assert!(matches!(drafts[0].body, EventBody::ToolCall { ref name, .. } if name == "Read"));
/// ```
#[derive(Debug, Clone, Default)]
pub struct ClaudeCodeParser {
    session: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
    reason: Option<String>,
    /// The message id of the last `message_start` per parent, the item of its deltas.
    streaming: HashMap<Option<String>, String>,
}

impl ClaudeCodeParser {
    /// A parser at the start of a stream.
    pub fn new() -> Self {
        ClaudeCodeParser::default()
    }

    /// The drafts of one stdout line, in order.
    pub fn line(&mut self, line: &str) -> Vec<Draft> {
        if line.trim().is_empty() {
            return Vec::new();
        }
        let Ok(Value::Object(object)) = serde_json::from_str::<Value>(line) else {
            return vec![Draft::new(EventBody::Progress { text: line.to_owned(), stream: Stream::Out })];
        };
        let parent = text(object.get("parent_tool_use_id"));
        let drafts = match text(object.get("type")).as_deref() {
            Some("system") => {
                if text(object.get("subtype")).as_deref() == Some("init") {
                    self.session = text(object.get("session_id"));
                    self.model = text(object.get("model"));
                }
                Vec::new()
            }
            Some("assistant") => assistant(object.get("message")),
            Some("user") => user(object.get("message")),
            Some("stream_event") => self.stream_event(object.get("event"), &parent),
            Some("result") => vec![self.result(&object)],
            _ => Vec::new(),
        };
        drafts.into_iter().map(|draft| draft.parent(parent.clone())).collect()
    }

    /// The end of the run once the program exited with `exit_code`: the session and model of `init`, and the usage
    /// and reason of `result`.
    pub fn end(&self, exit_code: Option<i32>) -> HarnessEnd {
        HarnessEnd {
            exit_code,
            session: self.session.clone(),
            model: self.model.clone(),
            usage: self.usage.clone(),
            reason: self.reason.clone(),
        }
    }

    fn stream_event(&mut self, event: Option<&Value>, parent: &Option<String>) -> Vec<Draft> {
        let Some(event) = event else { return Vec::new() };
        match text(event.get("type")).as_deref() {
            Some("message_start") => {
                if let Some(id) = text(event.pointer("/message/id")) {
                    self.streaming.insert(parent.clone(), id);
                }
                Vec::new()
            }
            Some("content_block_delta") => {
                let Some(delta) = event.get("delta") else { return Vec::new() };
                let (piece, of) = match text(delta.get("type")).as_deref() {
                    Some("text_delta") => (text(delta.get("text")), DeltaOf::Message),
                    Some("thinking_delta") => (text(delta.get("thinking")), DeltaOf::Thought),
                    _ => return Vec::new(),
                };
                let Some(piece) = piece else { return Vec::new() };
                let mut draft = Draft::new(EventBody::Delta { text: piece, of });
                draft.item = self.streaming.get(parent).cloned();
                vec![draft]
            }
            _ => Vec::new(),
        }
    }

    fn result(&mut self, result: &serde_json::Map<String, Value>) -> Draft {
        let cost_usd = result.get("total_cost_usd").and_then(Value::as_f64);
        let usage = match result.get("modelUsage") {
            Some(Value::Object(models)) if !models.is_empty() => {
                let sum = |name: &str| models.values().filter_map(|model| model.get(name)?.as_u64()).sum();
                Usage {
                    input_tokens: sum("inputTokens"),
                    output_tokens: sum("outputTokens"),
                    cache_read_tokens: sum("cacheReadInputTokens"),
                    cache_write_tokens: sum("cacheCreationInputTokens"),
                    cost_usd,
                }
            }
            _ => {
                let tokens = |name: &str| result.get("usage").and_then(|usage| usage.get(name)).and_then(Value::as_u64);
                Usage {
                    input_tokens: tokens("input_tokens").unwrap_or(0),
                    output_tokens: tokens("output_tokens").unwrap_or(0),
                    cache_read_tokens: tokens("cache_read_input_tokens").unwrap_or(0),
                    cache_write_tokens: tokens("cache_creation_input_tokens").unwrap_or(0),
                    cost_usd,
                }
            }
        };
        self.usage = Some(usage.clone());
        self.reason = text(result.get("subtype"));
        Draft::new(EventBody::Usage(usage))
    }
}

/// The events of an `assistant` line's blocks.
fn assistant(message: Option<&Value>) -> Vec<Draft> {
    let Some(message) = message else { return Vec::new() };
    let id = text(message.get("id"));
    let with_id = |body| Draft { item: id.clone(), parent: None, body };
    blocks(message)
        .filter_map(|block| match text(block.get("type")).as_deref() {
            Some("text") => Some(with_id(EventBody::Message { role: Role::Assistant, text: text(block.get("text"))? })),
            Some("thinking") => Some(with_id(EventBody::Thought { text: text(block.get("thinking"))? })),
            Some("tool_use") => Some(
                Draft::new(EventBody::ToolCall {
                    name: text(block.get("name"))?,
                    input: block.get("input").cloned().unwrap_or(Value::Null),
                })
                .item(text(block.get("id"))?),
            ),
            _ => None,
        })
        .collect()
}

/// The events of a `user` line: its tool results and its text.
fn user(message: Option<&Value>) -> Vec<Draft> {
    let Some(message) = message else { return Vec::new() };
    if let Some(text) = text(message.get("content")) {
        return vec![Draft::new(EventBody::Message { role: Role::User, text })];
    }
    blocks(message)
        .filter_map(|block| match text(block.get("type")).as_deref() {
            Some("tool_result") => Some(
                Draft::new(EventBody::ToolResult {
                    output: block.get("content").cloned().unwrap_or(Value::Null),
                    is_error: block.get("is_error").and_then(Value::as_bool).unwrap_or(false),
                })
                .item(text(block.get("tool_use_id"))?),
            ),
            Some("text") => Some(Draft::new(EventBody::Message { role: Role::User, text: text(block.get("text"))? })),
            _ => None,
        })
        .collect()
}

fn blocks(message: &Value) -> impl Iterator<Item = &Value> {
    message.get("content").and_then(Value::as_array).into_iter().flatten()
}

fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one(parser: &mut ClaudeCodeParser, line: Value) -> Vec<Draft> {
        parser.line(&line.to_string())
    }

    #[test]
    fn init_gives_no_event_but_keeps_session_and_model() {
        let mut parser = ClaudeCodeParser::new();
        let line = json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "claude-haiku-5-5"});
        assert!(one(&mut parser, line).is_empty());
        let end = parser.end(Some(0));
        assert_eq!((end.session.as_deref(), end.model.as_deref()), (Some("s1"), Some("claude-haiku-5-5")));
        assert!(one(&mut parser, json!({"type": "system", "subtype": "status", "session_id": "s2"})).is_empty());
        assert_eq!(parser.end(None).session.as_deref(), Some("s1"));
    }

    #[test]
    fn assistant_blocks_give_messages_thoughts_and_tool_calls() {
        let mut parser = ClaudeCodeParser::new();
        let drafts = one(
            &mut parser,
            json!({"type": "assistant", "parent_tool_use_id": null, "message": {"id": "msg_1", "content": [
                {"type": "thinking", "thinking": "Read it first.", "signature": "x"},
                {"type": "text", "text": "Reading."},
                {"type": "tool_use", "id": "toolu_1", "name": "Read", "input": {"file_path": "/work/a.rs"}},
                {"type": "redacted_thinking", "data": "x"}
            ]}}),
        );
        assert_eq!(
            drafts,
            [
                Draft::new(EventBody::Thought { text: "Read it first.".into() }).item("msg_1"),
                Draft::new(EventBody::Message { role: Role::Assistant, text: "Reading.".into() }).item("msg_1"),
                Draft::new(EventBody::ToolCall { name: "Read".into(), input: json!({"file_path": "/work/a.rs"}) })
                    .item("toolu_1"),
            ]
        );
    }

    #[test]
    fn user_lines_give_tool_results_and_messages() {
        let mut parser = ClaudeCodeParser::new();
        let drafts = one(
            &mut parser,
            json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_1", "content": "1\tfn main() {}"},
                {"type": "tool_result", "tool_use_id": "toolu_2", "is_error": true,
                    "content": [{"type": "text", "text": "no such file"}]},
                {"type": "text", "text": "And then?"}
            ]}}),
        );
        assert_eq!(
            drafts,
            [
                Draft::new(EventBody::ToolResult { output: json!("1\tfn main() {}"), is_error: false }).item("toolu_1"),
                Draft::new(EventBody::ToolResult {
                    output: json!([{"type": "text", "text": "no such file"}]),
                    is_error: true
                })
                .item("toolu_2"),
                Draft::new(EventBody::Message { role: Role::User, text: "And then?".into() }),
            ]
        );
        let drafts = one(&mut parser, json!({"type": "user", "message": {"role": "user", "content": "Go on."}}));
        assert_eq!(drafts, [Draft::new(EventBody::Message { role: Role::User, text: "Go on.".into() })]);
    }

    #[test]
    fn deltas_take_the_message_id_of_their_start_and_their_parent() {
        let mut parser = ClaudeCodeParser::new();
        let start = |id: &str, parent: Value| {
            json!({"type": "stream_event", "parent_tool_use_id": parent,
                "event": {"type": "message_start", "message": {"id": id}}})
        };
        let delta = |delta: Value, parent: Value| {
            json!({"type": "stream_event", "parent_tool_use_id": parent,
                "event": {"type": "content_block_delta", "index": 0, "delta": delta}})
        };
        assert!(one(&mut parser, start("msg_main", Value::Null)).is_empty());
        assert!(one(&mut parser, start("msg_sub", json!("toolu_task"))).is_empty());
        let thought = one(&mut parser, delta(json!({"type": "thinking_delta", "thinking": "Hm"}), json!("toolu_task")));
        assert_eq!(
            thought,
            [Draft::new(EventBody::Delta { text: "Hm".into(), of: DeltaOf::Thought })
                .item("msg_sub")
                .parent(Some("toolu_task".into()))]
        );
        let text = one(&mut parser, delta(json!({"type": "text_delta", "text": "The"}), Value::Null));
        assert_eq!(text, [Draft::new(EventBody::Delta { text: "The".into(), of: DeltaOf::Message }).item("msg_main")]);
        let input = delta(json!({"type": "input_json_delta", "partial_json": "{\""}), Value::Null);
        assert!(one(&mut parser, input).is_empty());
        let stop = json!({"type": "stream_event", "event": {"type": "message_stop"}});
        assert!(one(&mut parser, stop).is_empty());
    }

    #[test]
    fn the_parent_tool_use_id_becomes_the_parent() {
        let mut parser = ClaudeCodeParser::new();
        let drafts = one(
            &mut parser,
            json!({"type": "assistant", "parent_tool_use_id": "toolu_task",
                "message": {"id": "msg_2", "content": [{"type": "text", "text": "Found it."}]}}),
        );
        assert_eq!(drafts[0].parent.as_deref(), Some("toolu_task"));
        assert_eq!(drafts[0].item.as_deref(), Some("msg_2"));
    }

    #[test]
    fn the_result_gives_usage_and_the_reason() {
        let mut parser = ClaudeCodeParser::new();
        let drafts = one(
            &mut parser,
            json!({"type": "result", "subtype": "error_max_turns", "is_error": true, "total_cost_usd": 0.25,
                "usage": {"input_tokens": 4, "output_tokens": 102, "cache_read_input_tokens": 31880,
                    "cache_creation_input_tokens": 7983}}),
        );
        let usage = Usage {
            input_tokens: 4,
            output_tokens: 102,
            cache_read_tokens: 31880,
            cache_write_tokens: 7983,
            cost_usd: Some(0.25),
        };
        assert_eq!(drafts, [Draft::new(EventBody::Usage(usage.clone()))]);
        let end = parser.end(Some(1));
        assert_eq!(end.reason.as_deref(), Some("error_max_turns"));
        assert_eq!(end.usage, Some(usage));
        assert_eq!(end.exit_code, Some(1));
    }

    /// The `usage` event of `result`, which must equal the end's usage.
    fn result_usage(result: Value) -> Usage {
        let mut parser = ClaudeCodeParser::new();
        let drafts = one(&mut parser, result);
        let [Draft { body: EventBody::Usage(usage), .. }] = drafts.as_slice() else { panic!("{drafts:?}") };
        assert_eq!(parser.end(Some(0)).usage.as_ref(), Some(usage));
        usage.clone()
    }

    /// The main loop's `usage` of the WebSearch run of `sandbox-real-run`.
    fn main_loop() -> Value {
        json!({"input_tokens": 13693, "output_tokens": 443, "cache_read_input_tokens": 68475,
            "cache_creation_input_tokens": 8540})
    }

    #[test]
    fn the_counts_of_one_model_cover_the_side_requests() {
        let usage = result_usage(json!({"type": "result", "subtype": "success", "total_cost_usd": 0.01351955,
            "usage": main_loop(),
            "modelUsage": {"claude-haiku-5-5": {"inputTokens": 13693, "outputTokens": 796,
                "cacheReadInputTokens": 68475, "cacheCreationInputTokens": 8540, "webSearchRequests": 1,
                "costUSD": 0.01351955}}}));
        let whole = Usage {
            input_tokens: 13693,
            output_tokens: 796,
            cache_read_tokens: 68475,
            cache_write_tokens: 8540,
            cost_usd: Some(0.01351955),
        };
        assert_eq!(usage, whole);
    }

    #[test]
    fn the_counts_of_two_models_are_summed() {
        let usage = result_usage(json!({"type": "result", "subtype": "success", "total_cost_usd": 0.5,
            "usage": main_loop(),
            "modelUsage": {
                "claude-opus-5-5": {"inputTokens": 13693, "outputTokens": 443, "cacheReadInputTokens": 68475,
                    "cacheCreationInputTokens": 8540},
                "claude-haiku-5-5": {"inputTokens": 7, "outputTokens": 353, "cacheReadInputTokens": 25}}}));
        let whole = Usage {
            input_tokens: 13700,
            output_tokens: 796,
            cache_read_tokens: 68500,
            cache_write_tokens: 8540,
            cost_usd: Some(0.5),
        };
        assert_eq!(usage, whole);
    }

    #[test]
    fn without_model_usage_the_counts_are_the_main_loop() {
        let main = Usage {
            input_tokens: 13693,
            output_tokens: 443,
            cache_read_tokens: 68475,
            cache_write_tokens: 8540,
            cost_usd: Some(0.25),
        };
        for model_usage in [None, Some(Value::Null), Some(json!({}))] {
            let mut result =
                json!({"type": "result", "subtype": "success", "total_cost_usd": 0.25, "usage": main_loop()});
            if let Some(model_usage) = model_usage {
                result["modelUsage"] = model_usage;
            }
            assert_eq!(result_usage(result.clone()), main, "{result}");
        }
    }

    #[test]
    fn an_unknown_line_gives_nothing_and_a_line_that_is_not_json_gives_progress() {
        let mut parser = ClaudeCodeParser::new();
        assert!(one(&mut parser, json!({"type": "rate_limit_event", "rate_limit_info": {}})).is_empty());
        assert!(parser.line("").is_empty());
        assert_eq!(
            parser.line("Error: not logged in"),
            [Draft::new(EventBody::Progress { text: "Error: not logged in".into(), stream: Stream::Out })]
        );
        assert_eq!(
            parser.line("[1, 2]"),
            [Draft::new(EventBody::Progress { text: "[1, 2]".into(), stream: Stream::Out })]
        );
    }

    #[test]
    fn the_arguments_are_the_harness_own() {
        assert_eq!(
            ClaudeCode::new().args(),
            ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]
        );
        assert_eq!(ClaudeCode::new().model("haiku").max_turns(3).args()[5..], ["--model", "haiku", "--max-turns", "3"]);
        assert_eq!(ClaudeCode::new().model("haiku").arg("--x").args()[5..], ["--model", "haiku", "--x"]);
        assert_eq!(
            ClaudeCode::new().max_turns(3).effort(Effort::High).arg("--x").args()[5..],
            ["--max-turns", "3", "--effort", "high", "--x"]
        );
        assert!(!ClaudeCode::new().model("haiku").args().contains(&"--effort".to_owned()));
    }
}
