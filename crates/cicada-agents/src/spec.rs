//! [`RunSpec`], the fixed spec of one agent run, and its own check ([`RunSpec::check`]).

use std::collections::BTreeMap;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mcp::split_tool;
use crate::policy::Refusal;

/// The most bytes of a spec's JSON, all of it, as it lives in the run's state: 256 KiB.
pub const MAX_SPEC_BYTES: usize = 256 * 1024;
/// The most arrays and objects inside each other in a spec's JSON, the spec itself included; within the 64 of a state
/// (`cicada::runtime::limits::MAX_DEPTH`).
pub const MAX_SPEC_DEPTH: usize = 32;
/// The names in `/in` that are the runner's own and that no input may take.
const RESERVED_INPUTS: [&str; 3] = ["run.json", "instructions", "skills"];
/// The most names in a skill file's path.
const MAX_SKILL_PATH_DEPTH: usize = 4;
/// The most characters of a name quoted in a refusal's message.
const QUOTED_CHARS: usize = 100;
/// The most stored inputs of a spec.
const MAX_STORED_INPUTS: usize = 16;
/// The most names in a stored input's path.
const MAX_STORED_PATH_DEPTH: usize = 8;

/// The fixed spec of one agent run: plain camelCase JSON that an author writes and the host checks with a
/// [`RunPolicy`](crate::RunPolicy). It holds no secret and no image reference, host, path or URL: the image, the
/// mounts, the egress profile and the tools are names in the host's catalog. A field it does not know fails to parse.
///
/// ```
/// use cicada_agents::RunSpec;
///
/// let spec: RunSpec = serde_json::from_value(serde_json::json!({
///     "harness": {"kind": "command", "argv": ["sh", "-c", "make test > /out/report.txt"]},
///     "image": "node-agent",
///     "prompt": "Run the tests and report",
///     "inputs": {"task.json": "{\"id\": 7}"}
/// }))
/// .unwrap();
/// assert!(spec.check().is_ok());
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct RunSpec {
    /// The agent program that runs.
    pub harness: HarnessSpec,
    /// The image, by its name in the catalog.
    pub image: String,
    /// The prompt, given to the program on stdin.
    pub prompt: String,
    /// Instruction files by name (`AGENTS.md`), each its text; a name ends in `.md`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub instructions: BTreeMap<String, String>,
    /// Skills by name, each its files by relative path (`SKILL.md`, `refs/api.md`) to their text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skills: BTreeMap<String, BTreeMap<String, String>>,
    /// Input files in `/in` by name, each its text. A large or binary input comes by reference, in `storedInputs`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, String>,
    /// Input files in `/in` by name, each a file of an earlier agent run's `/out` that the node copies in before the
    /// program starts (ADR 0104); at most 16, none of them a name of `inputs`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stored_inputs: BTreeMap<String, StoredInput>,
    /// The mounts, by their names in the catalog; each is mounted read-only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<String>,
    /// The Git commit to check out from one of the mounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<Checkout>,
    /// The egress profile, by its name in the catalog: the hosts the run may reach besides the LLM, which the catalog
    /// lists, through the run's door. None for no host. A `command` run with one gets a door without the LLM, which
    /// needs the catalog's door section for its settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress: Option<String>,
    /// The tools of the catalog's MCP servers the run may use, each `<server>/<tool>`, such as `github/create_issue`;
    /// a tool given twice is used once. Only a `claudeCode` run's door serves them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// The limits the author asks for; an unset one takes the policy's default.
    #[serde(default, skip_serializing_if = "PartialLimits::is_unset")]
    pub limits: PartialLimits,
    /// The JSON Schema (draft 2020-12) the run's result must match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// Whether the run gives back its changes in `/work` as one patch against the checked-out commit, in
    /// `/out/changes/changes.patch` (ADR 0105); only with a checkout.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changes: bool,
}

/// The agent program of a run, by `kind`; the names of `cicada-sandbox`'s harnesses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub enum HarnessSpec {
    /// Claude Code.
    ClaudeCode {
        /// The model, or Claude Code's own default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The most turns, or no limit of its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_turns: Option<u32>,
        /// What the run may spend on the LLM, in USD: at most 6 decimal places in JSON, whole micro-dollars in Rust;
        /// above 0 and at most the policy's maximum. Without it, the policy's default.
        #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::llm::usd::option")]
        #[schemars(with = "Option<f64>")]
        budget: Option<u64>,
        /// The API's server tools the run may use, by their names in the policy's LLM section, such as
        /// `web_search`; a name given twice is used once. None by default.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        server_tools: Vec<String>,
        /// The effort, as Claude Code's `--effort` takes it, or Claude Code's own default (`medium` on Claude Opus
        /// 5.5). A higher level thinks longer and uses more tokens of the budget. It needs an agent image of 0.39.0
        /// or later.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<Effort>,
        /// The models the run may ask for besides `model`, by their full IDs in the policy's LLM section, such as
        /// `claude-haiku-5-5` for its subagents: the run's door refuses any other. Claude Code's names `opus`,
        /// `sonnet`, `haiku` and `fable` stand for the model of that name among these and `model`, else for `model`.
        /// None by default. It needs an agent image of 0.43.0 or later.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        models: Vec<String>,
    },
    /// A plain command.
    Command {
        /// The program and its arguments; not empty.
        argv: Vec<String>,
    },
}

/// How much effort Claude Code spends on a turn, as its `--effort` takes it and the API's `output_config.effort`: the
/// levels of the pinned Claude Code, lowercase in JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Effort {
    /// `low`.
    Low,
    /// `medium`, Claude Code's default on Claude Opus 5.5.
    Medium,
    /// `high`.
    High,
    /// `xhigh`.
    Xhigh,
    /// `max`.
    Max,
}

/// The Git checkout of a run: a commit from a repository on one of the spec's mounts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Checkout {
    /// The mount that holds the repository, one of the spec's `mounts`.
    pub mount: String,
    /// The commit: 7 to 64 hex digits.
    pub commit: String,
}

impl Checkout {
    /// The checkout of `commit` from the repository on `mount`.
    pub fn new(mount: impl Into<String>, commit: impl Into<String>) -> Self {
        Checkout { mount: mount.into(), commit: commit.into() }
    }
}

/// A stored input of a [`RunSpec`]: a file of an earlier agent run's `/out`, by that run's outputs key
/// ([`RunEnd::outputs`](crate::RunEnd::outputs)) and the file's path under `/out`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct StoredInput {
    /// The earlier run's outputs key, as its end names it, such as `agent-3f2a…`.
    pub outputs: String,
    /// The file's path under that run's `/out`: 1 to 8 names joined by `/`, such as `result.json` or `data/a.csv`.
    pub path: String,
}

impl StoredInput {
    /// The file `path` of the outputs `outputs`.
    pub fn new(outputs: impl Into<String>, path: impl Into<String>) -> Self {
        StoredInput { outputs: outputs.into(), path: path.into() }
    }
}

/// Limits of which each may be unset: those a spec asks for, or the maximum of a group in the catalog.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct PartialLimits {
    /// The longest the run may take.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "cicada::time::serde_duration::option")]
    #[schemars(with = "Option<String>")]
    pub time: Option<Duration>,
    /// CPU in thousandths of a core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millis: Option<u64>,
    /// Memory in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// The most bytes of outputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_bytes: Option<u64>,
    /// The most bytes of stored inputs, all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_bytes: Option<u64>,
}

impl PartialLimits {
    /// True when no limit is set.
    pub fn is_unset(&self) -> bool {
        *self == PartialLimits::default()
    }
}

impl RunSpec {
    /// A spec that runs `harness` in the catalog's image `image` with `prompt`, and nothing else; set the other fields
    /// on it.
    pub fn new(harness: HarnessSpec, image: impl Into<String>, prompt: impl Into<String>) -> Self {
        RunSpec {
            harness,
            image: image.into(),
            prompt: prompt.into(),
            instructions: BTreeMap::new(),
            skills: BTreeMap::new(),
            inputs: BTreeMap::new(),
            stored_inputs: BTreeMap::new(),
            mounts: Vec::new(),
            checkout: None,
            egress: None,
            tools: Vec::new(),
            limits: PartialLimits::default(),
            output_schema: None,
            changes: false,
        }
    }

    /// The spec's own check, which needs no policy: the first rule it breaks, in this order, as a [`Refusal`] whose
    /// message names the item. `spec.size`, `spec.text` and `spec.depth`; then per input `input.name` and
    /// `input.reserved`; `input.count`, then per stored input `input.name`, `input.reserved`, `input.outputs` and
    /// `input.path`; per instruction `instruction.name`, per skill `skill.name` and `skill.path`; then
    /// `harness.argv`, `checkout.commit`, `checkout.mount`, `egress.name`, `tool.name`, `tool.harness`,
    /// `changes.checkout` and `schema.invalid`. See the crate's list of rules.
    pub fn check(&self) -> Result<(), Refusal> {
        let json = serde_json::to_value(self).expect("a spec has string keys and no float that JSON cannot hold");
        let bytes = json.to_string().len();
        if bytes > MAX_SPEC_BYTES {
            return Err(Refusal::new("spec.size", format!("the spec is {bytes} bytes, over {MAX_SPEC_BYTES}")));
        }
        walk(&json)?;
        for name in self.inputs.keys() {
            check_name("input.name", "input", name)?;
            if RESERVED_INPUTS.contains(&name.as_str()) {
                return Err(Refusal::new(
                    "input.reserved",
                    format!("input {}: the runner keeps its own file under that name in /in", quoted(name)),
                ));
            }
        }
        self.check_stored_inputs()?;
        for name in self.instructions.keys() {
            check_name("instruction.name", "instruction", name)?;
            if !name.ends_with(".md") {
                return Err(Refusal::new(
                    "instruction.name",
                    format!("instruction {}: the name must end in .md", quoted(name)),
                ));
            }
        }
        for (name, files) in &self.skills {
            check_name("skill.name", "skill", name)?;
            check_skill(name, files)?;
        }
        if let HarnessSpec::Command { argv } = &self.harness
            && argv.is_empty()
        {
            return Err(Refusal::new("harness.argv", "the command's argv is empty"));
        }
        if let Some(checkout) = &self.checkout {
            let commit = &checkout.commit;
            if !(7..=64).contains(&commit.len()) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Refusal::new(
                    "checkout.commit",
                    format!("commit {}: a commit is 7 to 64 hex digits", quoted(commit)),
                ));
            }
            if !self.mounts.contains(&checkout.mount) {
                return Err(Refusal::new(
                    "checkout.mount",
                    format!("checkout mount {}: not one of the spec's mounts", quoted(&checkout.mount)),
                ));
            }
        }
        if let Some(profile) = &self.egress {
            check_name("egress.name", "egress profile", profile)?;
        }
        for tool in &self.tools {
            if split_tool(tool).is_none() {
                let why = "a tool is <server>/<tool>, the server 1 to 32 lowercase letters, digits and '-', the tool 1 \
                           to 64 letters, digits, '_' and '-'";
                return Err(Refusal::new("tool.name", format!("tool {}: {why}", quoted(tool))));
            }
        }
        if let (HarnessSpec::Command { .. }, Some(tool)) = (&self.harness, self.tools.first()) {
            return Err(Refusal::new(
                "tool.harness",
                format!("tool {}: only a claudeCode run's door serves tools", quoted(tool)),
            ));
        }
        if self.changes && self.checkout.is_none() {
            return Err(Refusal::new("changes.checkout", "the spec asks for changes and has no checkout"));
        }
        if let Some(schema) = &self.output_schema {
            compile(schema)
                .map(|_| ())
                .map_err(|why| Refusal::new("schema.invalid", format!("the output schema: {why}")))?;
        }
        Ok(())
    }
}

impl RunSpec {
    /// The rules of the stored inputs: at most 16 (`input.count`); each name an input's name (`input.name`,
    /// `input.reserved`) and not one of `inputs` (`input.name`), its `outputs` a container name (`input.outputs`), and
    /// its path 1 to 8 names joined by `/` (`input.path`).
    fn check_stored_inputs(&self) -> Result<(), Refusal> {
        let count = self.stored_inputs.len();
        if count > MAX_STORED_INPUTS {
            let message = format!("the spec has {count} stored inputs, over {MAX_STORED_INPUTS}");
            return Err(Refusal::new("input.count", message));
        }
        for (name, stored) in &self.stored_inputs {
            let item = || format!("stored input {}", quoted(name));
            check_name("input.name", "stored input", name)?;
            if RESERVED_INPUTS.contains(&name.as_str()) {
                let why = "the runner keeps its own file under that name in /in";
                return Err(Refusal::new("input.reserved", format!("{}: {why}", item())));
            }
            if self.inputs.contains_key(name) {
                return Err(Refusal::new("input.name", format!("{}: also one of the spec's inputs", item())));
            }
            if cicada_containers::check_container_name(&stored.outputs).is_err() {
                let why = "not an outputs key: a letter or digit first, then only letters, digits, '_', '.' and '-', \
                           at most 200 characters";
                let message = format!("{}: outputs {}: {why}", item(), quoted(&stored.outputs));
                return Err(Refusal::new("input.outputs", message));
            }
            let parts: Vec<&str> = stored.path.split('/').collect();
            if parts.len() > MAX_STORED_PATH_DEPTH || !parts.iter().all(|part| is_name(part)) {
                let why = format!("a path is 1 to {MAX_STORED_PATH_DEPTH} names joined by '/'");
                return Err(Refusal::new("input.path", format!("{}: path {}: {why}", item(), quoted(&stored.path))));
            }
        }
        Ok(())
    }
}

/// Checks every string and key for a NUL character (`spec.text`), then the nesting (`spec.depth`), without recursion.
fn walk(json: &Value) -> Result<(), Refusal> {
    let Some(deepest) = depth_without_nul(json) else {
        return Err(Refusal::new("spec.text", "a string or key of the spec holds a NUL character"));
    };
    if deepest > MAX_SPEC_DEPTH {
        return Err(Refusal::new(
            "spec.depth",
            format!("the spec has {deepest} arrays and objects inside each other, over {MAX_SPEC_DEPTH}"),
        ));
    }
    Ok(())
}

/// The most arrays and objects inside each other in `json`, itself included; `None` when a string or key holds a NUL
/// character. Without recursion.
pub(crate) fn depth_without_nul(json: &Value) -> Option<usize> {
    let mut deepest = 0;
    let mut stack = vec![(json, 0usize)];
    while let Some((value, depth)) = stack.pop() {
        let (nul, depth) = match value {
            Value::String(text) => (text.contains('\0'), depth),
            Value::Array(items) => {
                stack.extend(items.iter().map(|item| (item, depth + 1)));
                (false, depth + 1)
            }
            Value::Object(map) => {
                stack.extend(map.values().map(|item| (item, depth + 1)));
                (map.keys().any(|key| key.contains('\0')), depth + 1)
            }
            _ => (false, depth),
        };
        if nul {
            return None;
        }
        deepest = deepest.max(depth);
    }
    Some(deepest)
}

/// Whether `name` is a name: a letter or digit, then up to 99 letters, digits, `.`, `_` or `-`.
fn is_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
        && name.len() <= 100
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Refuses with `rule` unless `name` is a name; the message names the `item`.
fn check_name(rule: &str, item: &str, name: &str) -> Result<(), Refusal> {
    if is_name(name) {
        return Ok(());
    }
    let why = "a name is 1 to 100 letters, digits, '.', '_' or '-', and starts with a letter or digit";
    Err(Refusal::new(rule, format!("{item} {}: {why}", quoted(name))))
}

/// The files of skill `name`: each path is names joined by `/`, at most 4 deep; no file is a folder of another; and
/// `SKILL.md` is there, as Claude Code ignores a folder without one.
fn check_skill(name: &str, files: &BTreeMap<String, String>) -> Result<(), Refusal> {
    let refuse = |why: String| Refusal::new("skill.path", format!("skill {}: {why}", quoted(name)));
    for path in files.keys() {
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() > MAX_SKILL_PATH_DEPTH || !parts.iter().all(|part| is_name(part)) {
            let why = format!("a path is 1 to {MAX_SKILL_PATH_DEPTH} names joined by '/'");
            return Err(refuse(format!("file {}: {why}", quoted(path))));
        }
        for end in 1..parts.len() {
            let folder = parts[..end].join("/");
            if files.contains_key(&folder) {
                return Err(refuse(format!("file {} is a folder of file {}", quoted(&folder), quoted(path))));
            }
        }
    }
    if !files.contains_key("SKILL.md") {
        return Err(refuse("it has no SKILL.md".into()));
    }
    Ok(())
}

/// Compiles `schema` as `cicada-axum`'s check does: draft 2020-12, no format asserted, nothing loaded from outside it.
pub(crate) fn compile(schema: &Value) -> Result<jsonschema::Validator, String> {
    let options = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .should_validate_formats(false)
        .with_retriever(NoRetriever);
    // One line: a reason may hold line breaks.
    options.build(schema).map_err(|e| one_line(&e.to_string()))
}

/// `text` on one line, its whitespace runs as one space.
pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A retriever that refuses every address: the check loads nothing outside the schema.
struct NoRetriever;

impl jsonschema::Retrieve for NoRetriever {
    fn retrieve(&self, uri: &jsonschema::Uri<String>) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        Err(format!("{uri} is outside the schema, and the check loads nothing").into())
    }
}

/// `text` quoted for a message, cut after 100 characters.
pub(crate) fn quoted(text: &str) -> String {
    match text.char_indices().nth(QUOTED_CHARS) {
        Some((at, _)) => format!("{:?}…", &text[..at]),
        None => format!("{text:?}"),
    }
}
