//! `cicada-sandbox mcp`: Claude Code's local MCP server with the sandbox's built-in tools (ADR 0097), which touch only
//! the run's own files.
//!
//! - `submit_result` takes `{"result"}`, checks it against the run's output schema at once, and writes a valid one to
//!   `<out>/result.json`; an invalid one is a tool error naming its first 20 problems, each cut at 1 KiB, and nothing
//!   is written.
//! - `report_progress` takes `{"message"}` of 1 to 2,000 characters and answers `ok`; the runner reads the call in
//!   Claude Code's stream and emits it as `progress`.
//! - `add_artifact` takes `{"path", "name"?}` and copies a regular file at or below `<work>` to
//!   `<out>/artifacts/<name>`: a name of 1 to 100 characters of `A-Z a-z 0-9 . _ -`, a file of at most 10 MiB, at most
//!   100 files. These rules keep the agent tidy; they are no security boundary.
//!
//! The protocol is JSON-RPC 2.0, one message per line: `initialize`, `ping`, `tools/list` and `tools/call`.
//!
//! ```
//! use cicada_sandbox::mcp::Server;
//! use serde_json::json;
//!
//! let out = tempfile::tempdir().unwrap();
//! let server = Server::new(Some(json!({"type": "object", "required": ["summary"]})), out.path(), "/work").unwrap();
//! let call = |result: serde_json::Value| {
//!     let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
//!         "params": {"name": "submit_result", "arguments": {"result": result}}});
//!     server.answer(request.to_string().as_bytes()).unwrap()
//! };
//! assert_eq!(call(json!({"title": "x"}))["result"]["isError"], true);
//! assert_eq!(call(json!({"summary": "Done."}))["result"]["isError"], false);
//! assert_eq!(std::fs::read_to_string(out.path().join("result.json")).unwrap(), "{\"summary\":\"Done.\"}\n");
//! ```

use std::fs::{self, File};
use std::io::{self, BufRead, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use jsonschema::Validator;
use serde_json::{Map, Value, json};

use crate::RunFile;

/// The protocol versions the server speaks, oldest first. It answers `initialize` with the client's version when it is
/// one of these, and otherwise with the last.
pub const PROTOCOL_VERSIONS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

/// The server's name in Claude Code's MCP config; Claude Code calls its tools `mcp__cicada__<tool>`.
pub const SERVER_NAME: &str = "cicada";

/// The most bytes of one artifact: 10 MiB.
pub const ARTIFACT_MAX_BYTES: u64 = 10 << 20;

/// The most files `<out>/artifacts` holds.
pub const ARTIFACT_MAX_FILES: usize = 100;

/// The most characters of a progress message.
pub const PROGRESS_MAX_CHARS: usize = 2000;

/// The most problems an invalid result's tool error names.
const MOST_PROBLEMS: usize = 20;

/// The most bytes of one problem an invalid result's tool error names: it quotes the wrong value.
const PROBLEM_MAX_BYTES: usize = 1024;

/// The file a valid result is written to before it is renamed to `result.json`; the runner removes one left behind.
pub(crate) const PARTIAL_RESULT: &str = ".result.json.partial";

/// The tool name of `report_progress` in Claude Code's stream.
pub(crate) const PROGRESS_TOOL: &str = "mcp__cicada__report_progress";

/// The MCP server of one run: the run's output schema, its output folder and its work folder.
pub struct Server {
    /// The output schema as `run.json` holds it, and its validator.
    schema: Option<(Value, Validator)>,
    output: PathBuf,
    work: PathBuf,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("schema", &self.schema.as_ref().map(|(schema, _)| schema))
            .field("output", &self.output)
            .field("work", &self.work)
            .finish()
    }
}

/// A JSON-RPC error: its code and message.
type RpcError = (i64, String);

impl Server {
    /// The server of the run of `<input>/run.json`. `Err` with why, when the file cannot be read or its schema does
    /// not compile.
    pub fn open(input: &Path, output: impl Into<PathBuf>, work: impl Into<PathBuf>) -> Result<Server, String> {
        let path = input.join("run.json");
        let text = fs::read_to_string(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        Server::new(RunFile::parse(&text)?.output_schema, output, work)
    }

    /// The server of a run with `output_schema`, writing to `output` and copying artifacts from `work`. `Err` when the
    /// schema does not compile.
    pub fn new(
        output_schema: Option<Value>,
        output: impl Into<PathBuf>,
        work: impl Into<PathBuf>,
    ) -> Result<Server, String> {
        let schema = match output_schema {
            Some(schema) => {
                let validator = crate::schema::validator(&schema)
                    .map_err(|why| format!("the output schema does not compile: {why}"))?;
                Some((schema, validator))
            }
            None => None,
        };
        Ok(Server { schema, output: output.into(), work: work.into() })
    }

    /// Answers each line of `input` on `output`, one line per answer, until `input` ends.
    pub fn serve(&self, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
        let mut line = Vec::new();
        loop {
            line.clear();
            if input.read_until(b'\n', &mut line)? == 0 {
                return Ok(());
            }
            if let Some(answer) = self.answer(&line) {
                let mut text = serde_json::to_vec(&answer)?;
                text.push(b'\n');
                output.write_all(&text)?;
                output.flush()?;
            }
        }
    }

    /// The answer to one line: none for an empty line, a notification or a response of the client; `-32700` for a
    /// line that is not JSON, `-32600` for one that is not a request, `-32601` for a method the server does not know,
    /// and `-32602` for a call of a tool it does not have. A line nested deeper than the parser's 128 levels answers
    /// `-32700` with the `id` that a flat scan finds at its top level, so the client's call does not wait for its
    /// timeout.
    pub fn answer(&self, line: &[u8]) -> Option<Value> {
        if line.trim_ascii().is_empty() {
            return None;
        }
        let message = match serde_json::from_slice::<Value>(line) {
            Ok(Value::Object(message)) => message,
            Ok(_) => return Some(error(Value::Null, -32600, "a message is one JSON object".into())),
            Err(why) => {
                let id =
                    if why.to_string().starts_with("recursion limit exceeded") { top_level_id(line) } else { None };
                return Some(error(id.unwrap_or(Value::Null), -32700, format!("the line is not JSON: {why}")));
            }
        };
        let id = message.get("id").cloned();
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            // A response to a request of the server, which sends none, needs no answer.
            if id.is_some() && (message.contains_key("result") || message.contains_key("error")) {
                return None;
            }
            return Some(error(id.unwrap_or(Value::Null), -32600, "a request needs a method".into()));
        };
        // A notification, such as `notifications/initialized` or `notifications/cancelled`, gets no answer.
        let id = id?;
        let params = message.get("params").unwrap_or(&Value::Null);
        let result = match method {
            "initialize" => Ok(self.initialize(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tools()})),
            "tools/call" => self.call(params),
            _ => Err((-32601, format!("the method {method} is not one of this server"))),
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => error(id, code, message),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let asked = params.get("protocolVersion").and_then(Value::as_str);
        let version = asked.filter(|asked| PROTOCOL_VERSIONS.contains(asked)).unwrap_or(PROTOCOL_VERSIONS[3]);
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
        })
    }

    /// The three tools with their input schemas.
    pub fn tools(&self) -> Value {
        let (submit, description) = match &self.schema {
            Some((schema, _)) => (
                submit_schema(schema),
                "Submits the run's answer as `result`. It is checked against the run's output schema at once: an \
                 answer that does not match is refused with its problems and nothing is saved, so fix it and call \
                 again. The last valid answer counts. Give your answer through this tool.",
            ),
            None => (submit_schema(&json!({})), "Submits the run's answer as `result`. The last call counts."),
        };
        let work = self.work.display();
        json!([
            {
                "name": "submit_result",
                "description": description,
                "inputSchema": submit,
            },
            {
                "name": "report_progress",
                "description": "Reports progress on the run in one short message, for the people who follow it.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "message": {"type": "string", "minLength": 1, "maxLength": PROGRESS_MAX_CHARS},
                    },
                    "required": ["message"],
                },
            },
            {
                "name": "add_artifact",
                "description": format!(
                    "Keeps a copy of a file at or below {work} as an artifact of the run: at most 10 MiB, at most \
                     {ARTIFACT_MAX_FILES} artifacts. A name used again replaces that artifact."
                ),
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": format!("The file, at or below {work}.")},
                        "name": {
                            "type": "string",
                            "pattern": "^[A-Za-z0-9._-]{1,100}$",
                            "description": "The artifact's name; the file's own name without it.",
                        },
                    },
                    "required": ["path"],
                },
            },
        ])
    }

    fn call(&self, params: &Value) -> Result<Value, RpcError> {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Err((-32602, "tools/call needs the tool's name".into()));
        };
        let empty = Map::new();
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => &empty,
            Some(Value::Object(arguments)) => arguments,
            Some(_) => return Err((-32602, "the arguments of tools/call are not an object".into())),
        };
        let outcome = match name {
            "submit_result" => self.submit_result(arguments),
            "report_progress" => report_progress(arguments),
            "add_artifact" => self.add_artifact(arguments),
            _ => return Err((-32602, format!("the tool {name} is not one of this server"))),
        };
        let (text, is_error) = match outcome {
            Ok(text) => (text, false),
            Err(text) => (text, true),
        };
        Ok(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
    }

    fn submit_result(&self, arguments: &Map<String, Value>) -> Result<String, String> {
        let Some(result) = arguments.get("result") else {
            return Err("`result` is missing: call submit_result with the answer as `result`.".into());
        };
        if let Some((_, validator)) = &self.schema {
            let mut problems = crate::schema::problems(validator, result, MOST_PROBLEMS + 1)?;
            if !problems.is_empty() {
                let more = problems.len() > MOST_PROBLEMS;
                problems.truncate(MOST_PROBLEMS);
                let mut text = "The result does not match the run's output schema, and nothing was saved. Fix it \
                                and call submit_result again.\n"
                    .to_owned();
                for problem in problems {
                    let cut = problem.floor_char_boundary(PROBLEM_MAX_BYTES);
                    text += &format!("- {}\n", &problem[..cut]);
                }
                if more {
                    text += &format!("- and more after these {MOST_PROBLEMS}\n");
                }
                return Err(text.trim_end().to_owned());
            }
        }
        let partial = self.output.join(PARTIAL_RESULT);
        let mut text = serde_json::to_vec(result).map_err(|error| error.to_string())?;
        text.push(b'\n');
        fs::write(&partial, text)
            .and_then(|()| fs::rename(&partial, self.output.join("result.json")))
            .map_err(|error| format!("cannot save the result: {error}"))?;
        Ok("The result is saved. A later valid call replaces it.".into())
    }

    fn add_artifact(&self, arguments: &Map<String, Value>) -> Result<String, String> {
        let work = self.work.display();
        let Some(path) = arguments.get("path").and_then(Value::as_str) else {
            return Err(format!("`path` must be a string: a file at or below {work}."));
        };
        let name = match arguments.get("name") {
            None | Some(Value::Null) => Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| format!("{path} has no file name: give the artifact a `name`."))?,
            Some(Value::String(name)) => name.as_str(),
            Some(_) => return Err("`name` must be a string.".into()),
        };
        check_name(name)?;
        let folder = fs::canonicalize(&self.work).map_err(|error| format!("cannot read {work}: {error}"))?;
        let file = fs::canonicalize(self.work.join(path)).map_err(|error| format!("cannot read {path}: {error}"))?;
        if !file.starts_with(&folder) {
            return Err(format!("{path} is not at or below {work}: an artifact is a file of the work folder."));
        }
        let meta = fs::metadata(&file).map_err(|error| format!("cannot read {path}: {error}"))?;
        if !meta.is_file() {
            return Err(format!("{path} is not a regular file."));
        }
        if meta.len() > ARTIFACT_MAX_BYTES {
            return Err(format!("{path} has {} bytes; an artifact has at most 10 MiB.", meta.len()));
        }
        let artifacts = self.output.join("artifacts");
        let cannot = |error: io::Error| format!("cannot keep the artifact: {error}");
        fs::create_dir_all(&artifacts).map_err(cannot)?;
        let target = artifacts.join(name);
        if fs::symlink_metadata(&target).is_err() {
            let count = fs::read_dir(&artifacts).map_err(cannot)?.count();
            if count >= ARTIFACT_MAX_FILES {
                return Err(format!(
                    "the run has {count} artifacts, the most: replace one by giving its name, or keep this file in \
                     another way."
                ));
            }
        }
        let mut temp = tempfile::NamedTempFile::new_in(&artifacts).map_err(cannot)?;
        let mut source =
            File::open(&file).map_err(|error| format!("cannot read {path}: {error}"))?.take(ARTIFACT_MAX_BYTES + 1);
        let copied = io::copy(&mut source, &mut temp).map_err(cannot)?;
        if copied > ARTIFACT_MAX_BYTES {
            return Err(format!("{path} grew past 10 MiB while it was copied."));
        }
        temp.persist(&target).map_err(|error| cannot(error.error))?;
        Ok(format!("{path} is kept as the artifact {name}."))
    }
}

/// `report_progress`: a message of 1 to [`PROGRESS_MAX_CHARS`] characters.
fn report_progress(arguments: &Map<String, Value>) -> Result<String, String> {
    let message = arguments.get("message").and_then(Value::as_str).unwrap_or_default();
    let length = message.chars().count();
    if length == 0 || length > PROGRESS_MAX_CHARS {
        return Err(format!("`message` must be a string of 1 to 2,000 characters; it has {length}."));
    }
    Ok("ok".into())
}

/// An artifact's name: 1 to 100 characters of `A-Z a-z 0-9 . _ -`, not `.` or `..`.
fn check_name(name: &str) -> Result<(), String> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if name.is_empty() || name.len() > 100 || !name.chars().all(allowed) || name == "." || name == ".." {
        return Err(format!(
            "the name `{name}` is not an artifact's name: 1 to 100 characters of A-Z a-z 0-9 . _ -, and not . or ..; \
             give another `name`."
        ));
    }
    Ok(())
}

/// A JSON-RPC error answer.
/// The `id` of the top-level object of `line`, a string or a number, found without parsing the rest: its keys at the
/// first level are read, everything inside them is skipped.
fn top_level_id(line: &[u8]) -> Option<Value> {
    let start = line.iter().position(|b| !b.is_ascii_whitespace())?;
    if line[start] != b'{' {
        return None;
    }
    let mut depth = 0usize;
    let mut at = start;
    while at < line.len() {
        match line[at] {
            b'"' => {
                let end = string_end(line, at)?;
                if depth == 1 && &line[at..end] == b"\"id\"" {
                    let colon = end + line[end..].iter().position(|b| !b.is_ascii_whitespace())?;
                    if line[colon] == b':' {
                        return value_at(line, colon + 1);
                    }
                }
                at = end;
                continue;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        at += 1;
    }
    None
}

/// The index past the end of the string that starts with the quote at `start`.
fn string_end(line: &[u8], start: usize) -> Option<usize> {
    let mut at = start + 1;
    while at < line.len() {
        match line[at] {
            b'\\' => at += 2,
            b'"' => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

/// The string or number that starts at `start`, after whitespace.
fn value_at(line: &[u8], start: usize) -> Option<Value> {
    let start = start + line[start..].iter().position(|b| !b.is_ascii_whitespace())?;
    let end = match line[start] {
        b'"' => string_end(line, start)?,
        b'-' | b'0'..=b'9' => {
            let more = line[start..].iter().position(|b| !matches!(b, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'));
            start + more.unwrap_or(line.len() - start)
        }
        _ => return None,
    };
    serde_json::from_slice(&line[start..end]).ok()
}

fn error(id: Value, code: i64, message: String) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The input schema of `submit_result`: `{"result": <the output schema>}`. The output schema loses `$schema` and `$id`,
/// and its `$defs` and `definitions` move to the root's `$defs`, a name that is taken getting `_2`, `_3` and so on, so
/// every `$ref` to a definition is `#/$defs/<name>…`, the common shape. Any other local `$ref` points inside
/// `#/properties/result`. The submitted value is still checked against the output schema as it is.
fn submit_schema(schema: &Value) -> Value {
    let mut result = schema.clone();
    let mut defs = Map::new();
    // Each moved definition's old reference and its new one, as JSON pointer tokens.
    let mut moves = Vec::new();
    if let Value::Object(object) = &mut result {
        object.remove("$schema");
        object.remove("$id");
        for keyword in ["$defs", "definitions"] {
            let Some(Value::Object(definitions)) = object.remove(keyword) else { continue };
            for (name, definition) in definitions {
                let mut new = name.clone();
                for n in 2.. {
                    if !defs.contains_key(&new) {
                        break;
                    }
                    new = format!("{name}_{n}");
                }
                moves.push((
                    format!("#/{keyword}/{}", pointer_token(&name)),
                    format!("#/$defs/{}", pointer_token(&new)),
                ));
                defs.insert(new, definition);
            }
        }
    }
    let target = |target: &str| {
        for (old, new) in &moves {
            if let Some(rest) = target.strip_prefix(old.as_str())
                && (rest.is_empty() || rest.starts_with('/'))
            {
                return Some(format!("{new}{rest}"));
            }
        }
        (target == "#" || target.starts_with("#/")).then(|| format!("#/properties/result{}", &target[1..]))
    };
    rewrite_refs(&mut result, &target);
    defs.values_mut().for_each(|definition| rewrite_refs(definition, &target));
    let mut input = json!({"type": "object", "properties": {"result": result}, "required": ["result"]});
    if !defs.is_empty() {
        input["$defs"] = Value::Object(defs);
    }
    input
}

/// `name` as a token of a JSON pointer: `~` as `~0`, `/` as `~1`.
fn pointer_token(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

/// The keywords whose value is data, not a schema: a `$ref` in it is not a reference.
const DATA_KEYWORDS: [&str; 4] = ["const", "enum", "default", "examples"];

/// The keywords whose value maps names to schemas: a name there is not a keyword.
const SCHEMA_MAPS: [&str; 5] = ["properties", "patternProperties", "$defs", "definitions", "dependentSchemas"];

/// Rewrites each `$ref` of `schema` that `target` gives a new target. A plain name (`#step`) gets none, as its
/// `$anchor` moves with it.
fn rewrite_refs(schema: &mut Value, target: &dyn Fn(&str) -> Option<String>) {
    match schema {
        Value::Object(object) => {
            for (keyword, value) in object.iter_mut() {
                match keyword.as_str() {
                    "$ref" => {
                        if let Value::String(old) = value
                            && let Some(new) = target(old)
                        {
                            *old = new;
                        }
                    }
                    keyword if DATA_KEYWORDS.contains(&keyword) => {}
                    keyword if SCHEMA_MAPS.contains(&keyword) => {
                        if let Value::Object(schemas) = value {
                            schemas.values_mut().for_each(|schema| rewrite_refs(schema, target));
                        }
                    }
                    _ => rewrite_refs(value, target),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| rewrite_refs(item, target)),
        _ => {}
    }
}

/// Removes a partial result left behind; a folder of that name too.
pub(crate) fn remove_partial_result(output: &Path) -> io::Result<()> {
    let path = output.join(PARTIAL_RESULT);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
        Ok(_) => fs::remove_file(&path),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server with `schema` in a fresh output folder and work folder.
    struct Fixture {
        server: Server,
        out: tempfile::TempDir,
        work: tempfile::TempDir,
    }

    fn fixture(schema: Option<Value>) -> Fixture {
        let (out, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        Fixture { server: Server::new(schema, out.path(), work.path()).unwrap(), out, work }
    }

    impl Fixture {
        fn request(&self, method: &str, params: Value) -> Value {
            let line = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params}).to_string();
            let answer = self.server.answer(line.as_bytes()).unwrap();
            assert_eq!((&answer["jsonrpc"], &answer["id"]), (&json!("2.0"), &json!(7)), "{answer}");
            answer
        }

        /// Calls `tool`: `Ok` with the text of a result, `Err` with that of a tool error.
        fn call(&self, tool: &str, arguments: Value) -> Result<String, String> {
            let answer = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
            let result = &answer["result"];
            let text = result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{answer}")).to_owned();
            if result["isError"].as_bool().unwrap() { Err(text) } else { Ok(text) }
        }

        fn tool_schema(&self, tool: &str) -> Value {
            let tools = self.request("tools/list", json!({}))["result"]["tools"].clone();
            tools.as_array().unwrap().iter().find(|t| t["name"] == tool).unwrap()["inputSchema"].clone()
        }

        fn out(&self, name: &str) -> PathBuf {
            self.out.path().join(name)
        }

        fn work_file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.work.path().join(name);
            fs::write(&path, bytes).unwrap();
            path
        }
    }

    fn code(answer: &Value) -> i64 {
        answer["error"]["code"].as_i64().unwrap_or_else(|| panic!("{answer}"))
    }

    // The sandbox has a local MCP server.

    #[test]
    fn a_client_starts_a_session() {
        let fixture = fixture(None);
        let answer = fixture.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "claude-code", "version": "2.1.346"}}),
        );
        assert_eq!(answer["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(answer["result"]["serverInfo"]["name"], "cicada");
        assert_eq!(answer["result"]["capabilities"], json!({"tools": {}}));
        let tools = fixture.request("tools/list", json!({}))["result"]["tools"].clone();
        let names: Vec<&str> = tools.as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["submit_result", "report_progress", "add_artifact"]);
        for tool in tools.as_array().unwrap() {
            assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
            assert!(tool["description"].as_str().is_some_and(|text| !text.is_empty()), "{tool}");
            crate::schema::validator(&tool["inputSchema"]).unwrap();
        }
        assert_eq!(fixture.request("ping", Value::Null)["result"], json!({}));
    }

    #[test]
    fn an_unknown_or_missing_protocol_version_gets_the_latest() {
        let fixture = fixture(None);
        for params in [json!({"protocolVersion": "2099-01-01"}), json!({})] {
            assert_eq!(fixture.request("initialize", params)["result"]["protocolVersion"], "2025-11-25");
        }
        for version in PROTOCOL_VERSIONS {
            let answer = fixture.request("initialize", json!({"protocolVersion": version}));
            assert_eq!(answer["result"]["protocolVersion"], version);
        }
    }

    #[test]
    fn a_notification_or_a_response_gets_no_answer() {
        let server = fixture(None).server;
        for line in [
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 3}}),
            json!({"jsonrpc": "2.0", "method": "tools/call", "params": {"name": "nothing"}}),
            json!({"jsonrpc": "2.0", "id": 1, "result": {}}),
        ] {
            assert_eq!(server.answer(line.to_string().as_bytes()), None, "{line}");
        }
        assert_eq!(server.answer(b"  \r\n"), None);
    }

    #[test]
    fn each_error_has_its_code() {
        let fixture = fixture(None);
        let answer = fixture.request("resources/list", json!({}));
        assert_eq!(code(&answer), -32601);
        assert!(answer["error"]["message"].as_str().unwrap().contains("resources/list"));
        let answer = fixture.request("tools/call", json!({"name": "delete_everything", "arguments": {}}));
        assert_eq!(code(&answer), -32602);
        assert!(answer["error"]["message"].as_str().unwrap().contains("delete_everything"));
        assert_eq!(code(&fixture.request("tools/call", json!({"arguments": {}}))), -32602);
        assert_eq!(code(&fixture.request("tools/call", json!({"name": "submit_result", "arguments": [1]}))), -32602);
        let answer = fixture.server.answer(b"{\"jsonrpc\": \"2.0\", \"id\": 1,").unwrap();
        assert_eq!((code(&answer), &answer["id"]), (-32700, &Value::Null));
        assert_eq!(code(&fixture.server.answer(b"[1, 2]").unwrap()), -32600);
        let answer = fixture.server.answer(br#"{"jsonrpc": "2.0", "id": 4}"#).unwrap();
        assert_eq!((code(&answer), &answer["id"]), (-32600, &json!(4)));
    }

    /// Scenario: A request nested too deep.
    #[test]
    fn a_line_too_deep_is_answered_with_its_top_level_id() {
        let fixture = fixture(None);
        let deep = format!(r#"{}{{"id": 3}}{}"#, r#"{"a": "#.repeat(200), "}".repeat(200));
        let line = format!(
            r#"{{"jsonrpc": "2.0", "method": "tools/call", "params": {{"name": "submit_result", "arguments": {{"result": {deep}}}}}, "id": 7}}"#
        );
        let answer = fixture.server.answer(line.as_bytes()).unwrap();
        assert_eq!((code(&answer), &answer["id"]), (-32700, &json!(7)), "{answer}");
        let line = format!(r#"{{"id": "seven", "params": {deep}}}"#);
        assert_eq!(fixture.server.answer(line.as_bytes()).unwrap()["id"], "seven");
        let line = format!(r#"{{"params": {deep}, "note": ""id": 9"}}"#);
        assert_eq!(fixture.server.answer(line.as_bytes()).unwrap()["id"], Value::Null, "no id at the top level");
    }

    #[test]
    fn the_server_answers_line_by_line_until_its_input_ends() {
        let fixture = fixture(None);
        let input = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "not json",
            r#"{"jsonrpc":"2.0","id":"two","method":"ping"}"#,
        ]
        .join("\n");
        let mut output = Vec::new();
        fixture.server.serve(input.as_bytes(), &mut output).unwrap();
        let answers: Vec<Value> =
            String::from_utf8(output).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(answers.len(), 3, "{answers:?}");
        assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(code(&answers[1]), -32700);
        assert_eq!(answers[2], json!({"jsonrpc": "2.0", "id": "two", "result": {}}));
    }

    // A result is checked when it is submitted.

    #[test]
    fn an_invalid_then_a_valid_result() {
        let fixture = fixture(Some(json!({"type": "object", "required": ["summary"]})));
        let error = fixture.call("submit_result", json!({"result": {"title": "x"}})).unwrap_err();
        assert!(error.contains("summary"), "{error}");
        assert!(!fixture.out("result.json").exists());
        assert!(!fixture.out(PARTIAL_RESULT).exists());
        fixture.call("submit_result", json!({"result": {"summary": "Done."}})).unwrap();
        assert_eq!(fs::read_to_string(fixture.out("result.json")).unwrap(), "{\"summary\":\"Done.\"}\n");
        assert!(!fixture.out(PARTIAL_RESULT).exists());
        fixture.call("submit_result", json!({"result": {"summary": "Later."}})).unwrap();
        fixture.call("submit_result", json!({"result": {}})).unwrap_err();
        assert_eq!(fs::read_to_string(fixture.out("result.json")).unwrap(), "{\"summary\":\"Later.\"}\n");
        let error = fixture.call("submit_result", json!({"summary": "Done."})).unwrap_err();
        assert!(error.contains("`result` is missing"), "{error}");
    }

    /// Scenario: A large wrong value.
    #[test]
    fn each_problem_is_cut_at_1_kib() {
        let fixture = fixture(Some(json!({"type": "object", "properties": {"count": {"type": "number"}}})));
        let error = fixture.call("submit_result", json!({"result": {"count": "é".repeat(512 * 1024)}})).unwrap_err();
        let problems: Vec<&str> = error.lines().skip(1).collect();
        assert_eq!(problems.len(), 1, "{}", &error[..200]);
        assert!(
            problems[0].len() <= 2 + PROBLEM_MAX_BYTES && problems[0].starts_with("- at /count: "),
            "{}",
            problems[0].len()
        );
    }

    /// Every `$ref` in `schema`, in order.
    fn refs(schema: &Value) -> Vec<String> {
        match schema {
            Value::Object(object) => object
                .iter()
                .flat_map(|(keyword, value)| match (keyword.as_str(), value) {
                    ("$ref", Value::String(target)) => vec![target.clone()],
                    _ => refs(value),
                })
                .collect(),
            Value::Array(items) => items.iter().flat_map(refs).collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn a_schema_with_definitions() {
        #[derive(schemars::JsonSchema)]
        #[allow(dead_code)]
        struct Plan {
            steps: Vec<Step>,
        }
        #[derive(schemars::JsonSchema)]
        #[allow(dead_code)]
        struct Step {
            title: String,
            next: Option<Box<Step>>,
        }
        let schema = serde_json::to_value(schemars::schema_for!(Plan)).unwrap();
        assert_eq!(schema["properties"]["steps"]["items"]["$ref"], "#/$defs/Step", "{schema}");
        assert!(schema.get("$schema").is_some());
        let fixture = fixture(Some(schema));
        let tool = fixture.tool_schema("submit_result");
        let result = &tool["properties"]["result"];
        assert!(result.get("$defs").is_none() && result.get("$schema").is_none(), "{tool}");
        assert_eq!(tool["$defs"]["Step"]["properties"]["title"], json!({"type": "string"}), "{tool}");
        assert_eq!(result["properties"]["steps"]["items"]["$ref"], "#/$defs/Step", "{tool}");
        let targets = refs(&tool);
        assert!(targets.len() >= 2 && targets.iter().all(|target| target == "#/$defs/Step"), "{targets:?}");
        let plan = json!({"steps": [{"title": "Read", "next": {"title": "Fix", "next": null}}]});
        let listed = crate::schema::validator(&tool).unwrap();
        assert!(listed.is_valid(&json!({"result": plan})));
        assert!(!listed.is_valid(&json!({"result": {"steps": [{"title": "Read", "next": {"next": null}}]}})));
        fixture.call("submit_result", json!({"result": plan})).unwrap();
        let error = fixture.call("submit_result", json!({"result": {"steps": [{"title": 5}]}})).unwrap_err();
        assert!(error.contains("/steps/0/title"), "{error}");
    }

    #[test]
    fn definitions_move_to_the_root_and_data_stays() {
        let schema = json!({"$schema": "https://json-schema.org/draft/2020-12/schema", "$id": "https://x.test/plan",
            "type": "object",
            "properties": {
                "self": {"$ref": "#"},
                "deep": {"$ref": "#/properties/list"},
                "const": {"const": {"$ref": "#/$defs/A"}},
                "named": {"$ref": "#step"},
                "remote": {"$ref": "https://x.test/other"},
                "list": {"$anchor": "step", "type": "array", "items": {"$ref": "#/$defs/A"},
                    "examples": [{"$ref": "#"}]},
                "old": {"$ref": "#/definitions/A/properties/b"},
                "slash": {"$ref": "#/$defs/a~1b"},
            },
            "anyOf": [{"$ref": "#/$defs/A"}, {"$ref": "#/$defs/AB"}],
            "$defs": {"A": {"enum": [{"$ref": "#"}], "not": {"$ref": "#/$defs/A"}}, "AB": {}, "a/b": {}},
            "definitions": {"A": {"properties": {"b": {"$ref": "#/definitions/A"}}}, "A_2": {"$ref": "#"}}});
        assert_eq!(
            submit_schema(&schema),
            json!({"type": "object", "required": ["result"],
            "properties": {"result": {"type": "object",
                "properties": {
                    "self": {"$ref": "#/properties/result"},
                    "deep": {"$ref": "#/properties/result/properties/list"},
                    "const": {"const": {"$ref": "#/$defs/A"}},
                    "named": {"$ref": "#step"},
                    "remote": {"$ref": "https://x.test/other"},
                    "list": {"$anchor": "step", "type": "array", "items": {"$ref": "#/$defs/A"},
                        "examples": [{"$ref": "#"}]},
                    "old": {"$ref": "#/$defs/A_2/properties/b"},
                    "slash": {"$ref": "#/$defs/a~1b"},
                },
                "anyOf": [{"$ref": "#/$defs/A"}, {"$ref": "#/$defs/AB"}]}},
            "$defs": {
                "A": {"enum": [{"$ref": "#"}], "not": {"$ref": "#/$defs/A"}},
                "AB": {},
                "a/b": {},
                "A_2": {"properties": {"b": {"$ref": "#/$defs/A_2"}}},
                "A_2_2": {"$ref": "#/properties/result"},
            }})
        );
        // Every moved reference resolves; the remote one is left out, as nothing is loaded.
        let mut local = schema;
        local["properties"].as_object_mut().unwrap().remove("remote");
        crate::schema::validator(&submit_schema(&local)).unwrap();
    }

    #[test]
    fn without_a_schema_any_result_is_saved() {
        let fixture = fixture(None);
        let tool = fixture.tool_schema("submit_result");
        assert_eq!(tool, json!({"type": "object", "properties": {"result": {}}, "required": ["result"]}));
        fixture.call("submit_result", json!({"result": [1, "two"]})).unwrap();
        assert_eq!(fs::read_to_string(fixture.out("result.json")).unwrap(), "[1,\"two\"]\n");
        fixture.call("submit_result", json!({"result": null})).unwrap();
        assert_eq!(fs::read_to_string(fixture.out("result.json")).unwrap(), "null\n");
    }

    #[test]
    fn an_invalid_result_names_its_first_20_problems() {
        let properties: Map<String, Value> = (0..30).map(|n| (format!("f{n:02}"), json!({"type": "string"}))).collect();
        let fixture = fixture(Some(json!({"type": "object", "properties": properties})));
        let result: Map<String, Value> = (0..30).map(|n| (format!("f{n:02}"), json!(n))).collect();
        let error = fixture.call("submit_result", json!({"result": result})).unwrap_err();
        let problems: Vec<&str> = error.lines().filter(|line| line.starts_with("- at ")).collect();
        assert_eq!(problems.len(), 20, "{error}");
        assert!(error.ends_with("- and more after these 20"), "{error}");
        let fixture = self::fixture(Some(json!({"type": "object", "required": ["a", "b"]})));
        let error = fixture.call("submit_result", json!({"result": {}})).unwrap_err();
        assert_eq!(error.lines().filter(|line| line.starts_with("- at ")).count(), 2, "{error}");
        assert!(!error.contains("and more"), "{error}");
    }

    #[test]
    fn a_deep_result_is_checked_without_a_crash() {
        let schema = json!({"$defs": {"N": {"type": "array", "items": {"$ref": "#/$defs/N"}}}, "$ref": "#/$defs/N"});
        let fixture = fixture(Some(schema));
        let (mut deep, mut bad) = (json!([]), json!(1));
        for _ in 0..100 {
            deep = json!([deep]);
            bad = json!([bad]);
        }
        fixture.call("submit_result", json!({"result": deep})).unwrap();
        let error = fixture.call("submit_result", json!({"result": bad})).unwrap_err();
        assert!(error.contains("/0/0/0"), "{error}");
    }

    // An artifact comes from the work folder.

    #[test]
    fn an_artifact_is_a_copy_of_a_work_file() {
        let fixture = fixture(None);
        fixture.work_file("report.md", b"# Report\n");
        fixture.call("add_artifact", json!({"path": "report.md"})).unwrap();
        assert_eq!(fs::read_to_string(fixture.out("artifacts/report.md")).unwrap(), "# Report\n");
        let absolute = fixture.work_file("notes.txt", b"one");
        let text = fixture.call("add_artifact", json!({"path": absolute, "name": "Notes_1.txt"})).unwrap();
        assert!(text.contains("Notes_1.txt"), "{text}");
        assert_eq!(fs::read_to_string(fixture.out("artifacts/Notes_1.txt")).unwrap(), "one");
        fixture.work_file("notes.txt", b"two");
        fixture.call("add_artifact", json!({"path": "notes.txt", "name": "Notes_1.txt"})).unwrap();
        assert_eq!(fs::read_to_string(fixture.out("artifacts/Notes_1.txt")).unwrap(), "two");
        assert_eq!(fs::read_dir(fixture.out("artifacts")).unwrap().count(), 2);
    }

    #[test]
    fn a_bad_name_is_refused() {
        let fixture = fixture(None);
        fixture.work_file("a.txt", b"a");
        for name in ["", ".", "..", "a/b", "../a", "é.txt", "a b", &"a".repeat(101)] {
            let error = fixture.call("add_artifact", json!({"path": "a.txt", "name": name})).unwrap_err();
            assert!(error.contains("not an artifact's name"), "{name}: {error}");
        }
        fixture.work_file("with space.txt", b"a");
        let error = fixture.call("add_artifact", json!({"path": "with space.txt"})).unwrap_err();
        assert!(error.contains("not an artifact's name"), "{error}");
        assert!(fixture.call("add_artifact", json!({"path": "a.txt", "name": 5})).is_err());
        assert!(fixture.call("add_artifact", json!({"name": "a.txt"})).unwrap_err().contains("`path`"));
        assert!(!fixture.out("artifacts").exists() || fs::read_dir(fixture.out("artifacts")).unwrap().count() == 0);
        fixture.call("add_artifact", json!({"path": "a.txt", "name": "a".repeat(100)})).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_leaves_the_work_folder() {
        let fixture = fixture(None);
        let link = fixture.work.path().join("link");
        std::os::unix::fs::symlink("/etc/passwd", &link).unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "s").unwrap();
        std::os::unix::fs::symlink(outside.path(), fixture.work.path().join("dir")).unwrap();
        for path in [json!(link), json!("link"), json!("/etc/passwd"), json!("dir/secret.txt")] {
            let error = fixture.call("add_artifact", json!({"path": path, "name": "copy"})).unwrap_err();
            assert!(error.contains("not at or below"), "{path}: {error}");
        }
        let error = fixture.call("add_artifact", json!({"path": "../nothing-here.txt"})).unwrap_err();
        assert!(error.contains("cannot read"), "{error}");
        assert!(!fixture.out("artifacts").exists() || fs::read_dir(fixture.out("artifacts")).unwrap().count() == 0);
    }

    #[test]
    fn only_a_regular_file_of_at_most_10_mib_is_kept() {
        let fixture = fixture(None);
        fs::create_dir(fixture.work.path().join("folder")).unwrap();
        let error = fixture.call("add_artifact", json!({"path": "folder"})).unwrap_err();
        assert!(error.contains("not a regular file"), "{error}");
        let error = fixture.call("add_artifact", json!({"path": "missing.txt"})).unwrap_err();
        assert!(error.contains("cannot read missing.txt"), "{error}");
        let big = File::create(fixture.work.path().join("big.bin")).unwrap();
        big.set_len(ARTIFACT_MAX_BYTES + 1).unwrap();
        let error = fixture.call("add_artifact", json!({"path": "big.bin"})).unwrap_err();
        assert!(error.contains("at most 10 MiB"), "{error}");
        assert!(!fixture.out("artifacts/big.bin").exists());
        big.set_len(ARTIFACT_MAX_BYTES).unwrap();
        fixture.call("add_artifact", json!({"path": "big.bin"})).unwrap();
        assert_eq!(fs::metadata(fixture.out("artifacts/big.bin")).unwrap().len(), ARTIFACT_MAX_BYTES);
    }

    #[test]
    fn a_101st_artifact_is_refused_and_a_replacement_is_not() {
        let fixture = fixture(None);
        fixture.work_file("a.txt", b"a");
        for n in 0..ARTIFACT_MAX_FILES {
            fixture.call("add_artifact", json!({"path": "a.txt", "name": format!("a{n}")})).unwrap();
        }
        let error = fixture.call("add_artifact", json!({"path": "a.txt", "name": "a100"})).unwrap_err();
        assert!(error.contains("100 artifacts"), "{error}");
        assert!(!fixture.out("artifacts/a100").exists());
        fixture.call("add_artifact", json!({"path": "a.txt", "name": "a99"})).unwrap();
        assert_eq!(fs::read_dir(fixture.out("artifacts")).unwrap().count(), ARTIFACT_MAX_FILES);
    }

    // Progress.

    #[test]
    fn a_progress_message_has_1_to_2000_characters() {
        let fixture = fixture(None);
        assert_eq!(fixture.call("report_progress", json!({"message": "tests pass"})).unwrap(), "ok");
        fixture.call("report_progress", json!({"message": "é".repeat(2000)})).unwrap();
        for message in [json!(""), json!("é".repeat(2001)), json!(5), Value::Null] {
            let error = fixture.call("report_progress", json!({"message": message})).unwrap_err();
            assert!(error.contains("1 to 2,000 characters"), "{error}");
        }
    }

    #[test]
    fn a_partial_result_left_behind_is_removed() {
        let out = tempfile::tempdir().unwrap();
        remove_partial_result(out.path()).unwrap();
        fs::write(out.path().join(PARTIAL_RESULT), "{").unwrap();
        remove_partial_result(out.path()).unwrap();
        fs::create_dir_all(out.path().join(PARTIAL_RESULT).join("x")).unwrap();
        remove_partial_result(out.path()).unwrap();
        assert!(!out.path().join(PARTIAL_RESULT).exists());
    }
}
