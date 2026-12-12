//! `cicada-sandbox run` as a child process of the test, in folders of its own (`--in`, `--out`, `--work`), with
//! `Command` programs and a script that stands in for `claude`. The runner is never process 1 here, so it never
//! signals every process.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use cicada_sandbox::runner::LINE_CAP;
use serde_json::{Value, json};

/// The folders of one run and the script folder put first on the runner's `PATH`.
struct Run {
    root: tempfile::TempDir,
}

/// How a run ended: the runner's exit code, its stdout lines, the transcript's lines and `end.json`.
#[derive(Debug)]
struct Ended {
    code: Option<i32>,
    stdout: Vec<Value>,
    transcript: Vec<Value>,
    end: Value,
}

impl Run {
    fn new() -> Self {
        let run = Run { root: tempfile::tempdir().unwrap() };
        for folder in ["in", "out", "bin"] {
            fs::create_dir_all(run.root.path().join(folder)).unwrap();
        }
        run
    }

    fn input(&self) -> PathBuf {
        self.root.path().join("in")
    }

    fn out(&self) -> PathBuf {
        self.root.path().join("out")
    }

    fn work(&self) -> PathBuf {
        self.root.path().join("work")
    }

    /// Writes `run.json`.
    fn file(&self, file: Value) -> &Self {
        fs::write(self.input().join("run.json"), file.to_string()).unwrap();
        self
    }

    /// Writes a file of the inputs.
    fn input_file(&self, name: &str, text: &str) -> &Self {
        let path = self.input().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        self
    }

    /// Puts a script `claude` that runs `body` on the runner's `PATH`.
    fn claude(&self, body: &str) -> &Self {
        let path = self.root.path().join("bin/claude");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        self
    }

    fn start(&self) -> Child {
        let path = format!("{}:{}", self.root.path().join("bin").display(), std::env::var("PATH").unwrap());
        std::process::Command::new(env!("CARGO_BIN_EXE_cicada-sandbox"))
            .arg("run")
            .arg("--in")
            .arg(self.input())
            .arg("--out")
            .arg(self.out())
            .arg("--work")
            .arg(self.work())
            .env("PATH", path)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .stdout(fs::File::create(self.root.path().join("stdout.txt")).unwrap())
            .stderr(fs::File::create(self.root.path().join("stderr.txt")).unwrap())
            .spawn()
            .unwrap()
    }

    /// Waits for the runner, at most `limit`, and reads what it left.
    fn wait(&self, mut child: Child, limit: Duration) -> Ended {
        let deadline = Instant::now() + limit;
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("the runner did not end within {limit:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let stdout = fs::read_to_string(self.root.path().join("stdout.txt")).unwrap();
        for line in stdout.lines() {
            assert!(line.len() < LINE_CAP, "a stdout line of {} bytes", line.len());
        }
        let transcript = fs::read_to_string(self.out().join("transcript.jsonl")).unwrap_or_default();
        let end = fs::read_to_string(self.out().join("end.json")).map(|end| serde_json::from_str(&end).unwrap());
        Ended {
            code: status.code(),
            stdout: lines_of(&stdout),
            transcript: lines_of(&transcript),
            end: end.unwrap_or(Value::Null),
        }
    }

    fn run(&self) -> Ended {
        self.wait(self.start(), Duration::from_secs(30))
    }

    fn stderr(&self) -> String {
        fs::read_to_string(self.root.path().join("stderr.txt")).unwrap()
    }
}

fn lines_of(text: &str) -> Vec<Value> {
    text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

fn kinds(events: &[Value]) -> Vec<&str> {
    events.iter().map(|event| event["kind"].as_str().unwrap()).collect()
}

fn command(script: &str) -> Value {
    json!({"kind": "command", "argv": ["sh", "-c", script]})
}

impl Ended {
    fn outcome(&self) -> &str {
        self.end["outcome"].as_str().unwrap_or_else(|| panic!("{self:?}"))
    }

    fn message(&self) -> &str {
        self.end["message"].as_str().unwrap_or_default()
    }
}

/// Runs git in `dir` without the machine's own config.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A repository in `<root>/repo` with two commits: the first has `a.txt` (`one`) and the files given, the second
/// changes `a.txt` to `two` and adds `b.txt`. Returns the two commits.
fn repository(run: &Run, files: &[(&str, &str)]) -> (PathBuf, String, String) {
    let repo = run.root.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--quiet"]);
    fs::write(repo.join("a.txt"), "one\n").unwrap();
    for (name, text) in files {
        fs::write(repo.join(name), text).unwrap();
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "first"]);
    let first = git(&repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join("a.txt"), "two\n").unwrap();
    fs::write(repo.join("b.txt"), "b\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "second"]);
    let second = git(&repo, &["rev-parse", "HEAD"]);
    (repo, first, second)
}

// The runner reads one file.

#[test]
fn another_format_is_bad_input() {
    let run = Run::new();
    run.file(json!({"format": 2, "harness": command("touch started"), "prompt": ""}));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(2), "badInput"));
    assert!(ended.message().contains("format 2"), "{}", ended.message());
    assert!(!run.work().join("started").exists());
}

#[test]
fn an_unknown_field_is_bad_input_before_the_program_starts() {
    let run = Run::new();
    run.file(json!({"format": 1, "harness": command("touch started"), "prompt": "", "egress": ["example.com"]}));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(2), "badInput"));
    assert!(ended.message().contains("egress"), "{}", ended.message());
    assert!(!run.work().join("started").exists());
    assert!(ended.stdout.is_empty(), "{:?}", ended.stdout);
}

#[test]
fn a_schema_that_does_not_compile_is_bad_input_before_the_program_starts() {
    let run = Run::new();
    run.file(json!({"format": 1, "harness": command("touch started"), "prompt": "", "outputSchema": {"type": 5}}));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(2), "badInput"));
    assert!(ended.message().contains("output schema"), "{}", ended.message());
    assert!(!run.work().join("started").exists());
}

#[test]
fn a_missing_run_file_is_bad_input() {
    let run = Run::new();
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(2), "badInput"));
    assert!(ended.message().contains("run.json"), "{}", ended.message());
}

#[test]
fn an_output_folder_that_is_missing_is_bad_input_on_stderr() {
    let run = Run::new();
    run.file(json!({"format": 1, "harness": command("true"), "prompt": ""}));
    fs::remove_dir(run.out()).unwrap();
    let ended = run.run();
    assert_eq!(ended.code, Some(2));
    assert!(run.stderr().contains("not a writable folder"), "{}", run.stderr());
}

#[test]
fn a_usage_error_is_the_runner_own_failure_and_help_is_not() {
    let run = Run::new();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_cicada-sandbox"))
        .args(["run", "--out", run.out().to_str().unwrap(), "--egress", "all"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(6));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--egress"), "{output:?}");
    assert!(!run.out().join("end.json").exists());
    let help =
        std::process::Command::new(env!("CARGO_BIN_EXE_cicada-sandbox")).args(["run", "--help"]).output().unwrap();
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("--work"), "{help:?}");
}

// The runner prepares the work folder.

#[test]
fn a_checkout_holds_the_commit_and_leaves_the_mount_unchanged() {
    let run = Run::new();
    let (repo, first, second) = repository(&run, &[]);
    let before = git(&repo, &["status", "--porcelain", "--ignored"]);
    run.file(json!({"format": 1, "harness": command("cat a.txt; ls"), "prompt": "",
        "checkout": {"from": repo, "commit": first}}));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(0), "completed"), "{}", run.stderr());
    assert_eq!(fs::read_to_string(run.work().join("a.txt")).unwrap(), "one\n");
    assert!(!run.work().join("b.txt").exists());
    assert_eq!(git(&run.work(), &["rev-parse", "HEAD"]), first);
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), second);
    assert_eq!(git(&repo, &["status", "--porcelain", "--ignored"]), before);
    let progress: Vec<&str> = ended.stdout.iter().filter_map(|event| event["text"].as_str()).collect();
    assert!(progress[0].starts_with(&format!("Checking out {first}")), "{progress:?}");
    assert_eq!(progress[1..], ["one", "a.txt"]);
    assert_eq!(ended.transcript, ended.stdout);
}

#[test]
fn a_missing_commit_is_bad_input_before_the_program_starts() {
    let run = Run::new();
    let (repo, ..) = repository(&run, &[]);
    run.file(json!({"format": 1, "harness": command("touch started"), "prompt": "",
        "checkout": {"from": repo, "commit": "0123456789abcdef0123456789abcdef01234567"}}));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(2), "badInput"));
    assert!(ended.message().contains("cannot check out"), "{}", ended.message());
    assert!(!run.work().join("started").exists());
}

/// Scenario: Changes without a checkout.
#[test]
fn changes_without_a_checkout_are_bad_input() {
    let run = Run::new();
    run.file(json!({"format": 1, "harness": command("touch started"), "prompt": "", "changes": {"maxBytes": 1024}}));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(2), "badInput"));
    assert!(ended.message().contains("no checkout"), "{}", ended.message());
    assert!(!run.work().join("started").exists());
}

#[test]
fn without_a_checkout_the_work_folder_is_created_empty() {
    let run = Run::new();
    run.file(json!({"format": 1, "harness": command("ls -A; pwd"), "prompt": ""}));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed");
    let work = fs::canonicalize(run.work()).unwrap();
    assert_eq!(kinds(&ended.stdout), ["started", "progress", "ended"]);
    assert_eq!(ended.stdout[1]["text"], work.to_str().unwrap());
}

// Claude Code gets the run's own config.

/// A `claude` that keeps its arguments, prompt, config folder and config in the work folder, writes the session `s-1`,
/// prints its `init` and `result` lines and exits 0.
const KEEPS_ITS_CONFIG: &str = r#"printf '%s\n' "$@" > args.txt
cat > prompt.txt
echo "$CLAUDE_CONFIG_DIR" > config.txt
cp "$CLAUDE_CONFIG_DIR/mcp.json" mcp.json
cp "$CLAUDE_CONFIG_DIR/CLAUDE.md" claude.md
cp "$CLAUDE_CONFIG_DIR/settings.json" settings.json
ls "$CLAUDE_CONFIG_DIR/skills" > skills.txt
cp "$CLAUDE_CONFIG_DIR/skills/review/SKILL.md" skill.md
mkdir -p "$CLAUDE_CONFIG_DIR/projects/-work"
printf '{"type":"user","message":{"role":"user","content":"Review it."}}\n' > "$CLAUDE_CONFIG_DIR/projects/-work/s-1.jsonl"
echo '{"type":"system","subtype":"init","session_id":"s-1","model":"claude-haiku-5-5"}'
echo '{"type":"result","subtype":"success","total_cost_usd":0.5,"usage":{"input_tokens":3,"output_tokens":4}}'"#;

#[test]
fn claude_code_gets_the_instructions_the_skills_and_settings_of_its_own() {
    let run = Run::new();
    run.claude(KEEPS_ITS_CONFIG)
        .input_file("instructions/b.md", "Second.\n")
        .input_file("instructions/a.md", "First.\n\n")
        .input_file("instructions/notes.txt", "Not an instruction.")
        .input_file("skills/review/SKILL.md", "---\nname: review\n---\nReview.\n")
        .file(json!({"format": 1, "harness": {"kind": "claudeCode", "model": "haiku", "maxTurns": 3},
            "prompt": "Review it."}));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(0), "completed"), "{}", run.stderr());
    let work = run.work();
    let args: Vec<String> = fs::read_to_string(work.join("args.txt")).unwrap().lines().map(str::to_owned).collect();
    assert_eq!(
        args,
        [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--model",
            "haiku",
            "--max-turns",
            "3",
            "--setting-sources",
            "user",
            "--permission-mode",
            "bypassPermissions",
            "--mcp-config",
            &format!("{}/mcp.json", fs::read_to_string(work.join("config.txt")).unwrap().trim_end()),
            "--strict-mcp-config"
        ]
    );
    assert_eq!(fs::read_to_string(work.join("prompt.txt")).unwrap(), "Review it.");
    assert_eq!(fs::read_to_string(work.join("claude.md")).unwrap(), "First.\n\nSecond.\n");
    assert_eq!(fs::read_to_string(work.join("skills.txt")).unwrap(), "review\n");
    assert_eq!(fs::read_to_string(work.join("skill.md")).unwrap(), "---\nname: review\n---\nReview.\n");
    let settings: Value = serde_json::from_str(&fs::read_to_string(work.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings["env"]["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"], "1");
    assert_eq!(settings["permissions"]["defaultMode"], "bypassPermissions");
    assert_eq!(ended.end["session"], "s-1");
    assert_eq!(ended.end["model"], "claude-haiku-5-5");
    assert_eq!(ended.end["reason"], "success");
    assert_eq!(ended.end["usage"]["costUsd"], 0.5);
}

#[test]
fn the_checkout_claude_md_is_imported_after_the_run_instructions() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[("CLAUDE.md", "From the checkout.\n")]);
    run.claude(KEEPS_ITS_CONFIG)
        .input_file("instructions/a.md", "First.")
        .input_file("skills/review/SKILL.md", "Review.")
        .file(json!({"format": 1, "harness": {"kind": "claudeCode"}, "prompt": "",
            "checkout": {"from": repo, "commit": first}}));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    let instructions = fs::read_to_string(run.work().join("claude.md")).unwrap();
    assert_eq!(instructions, format!("First.\n\n@{}\n", run.work().join("CLAUDE.md").display()));
}

// The runner registers the MCP server of the built-in tools.

/// Starts the server `cicada` of an MCP config as Claude Code would, sends it `lines`, closes its stdin and returns its
/// answers.
fn talk_to_the_server(config: &Value, lines: &[Value]) -> Vec<Value> {
    use std::io::Write;

    let server = &config["mcpServers"]["cicada"];
    let args: Vec<&str> = server["args"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap()).collect();
    let mut child = std::process::Command::new(server["command"].as_str().unwrap())
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for line in lines {
        writeln!(stdin, "{line}").unwrap();
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    lines_of(&String::from_utf8(output.stdout).unwrap())
}

#[test]
fn the_runner_registers_the_server() {
    let run = Run::new();
    run.claude(KEEPS_ITS_CONFIG).input_file("skills/review/SKILL.md", "Review.").file(json!({"format": 1,
        "harness": {"kind": "claudeCode"}, "prompt": "", "outputSchema": serde_json::from_str::<Value>(SCHEMA).unwrap()}));
    let ended = run.run();
    assert_eq!(ended.outcome(), "invalidOutput", "{}", run.stderr());
    let config: Value = serde_json::from_str(&fs::read_to_string(run.work().join("mcp.json")).unwrap()).unwrap();
    assert_eq!(config["mcpServers"].as_object().unwrap().len(), 1, "{config}");
    let server = &config["mcpServers"]["cicada"];
    assert_eq!(server["type"], "stdio");
    let binary = fs::canonicalize(env!("CARGO_BIN_EXE_cicada-sandbox")).unwrap();
    assert_eq!(fs::canonicalize(server["command"].as_str().unwrap()).unwrap(), binary);
    assert_eq!(server["args"], json!(["mcp", "--in", run.input(), "--out", run.out(), "--work", run.work()]));
    let instructions = fs::read_to_string(run.work().join("claude.md")).unwrap();
    assert!(instructions.starts_with("Give your final answer by calling the tool `submit_result`"), "{instructions}");
    assert!(instructions.ends_with("The last valid answer counts.\n"), "{instructions}");

    let answers = talk_to_the_server(
        &config,
        &[
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "submit_result", "arguments": {"result": {"title": "x"}}}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "submit_result", "arguments": {"result": {"summary": "Done."}}}}),
        ],
    );
    assert_eq!(answers.len(), 3, "{answers:?}");
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!((&answers[1]["result"]["isError"], &answers[2]["result"]["isError"]), (&json!(true), &json!(false)));
    assert_eq!(fs::read_to_string(run.out().join("result.json")).unwrap(), "{\"summary\":\"Done.\"}\n");
}

#[test]
fn the_server_cannot_start_without_the_run_file() {
    let run = Run::new();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_cicada-sandbox"))
        .args(["mcp", "--in", run.input().to_str().unwrap(), "--out", run.out().to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(6));
    assert!(String::from_utf8_lossy(&output.stderr).contains("run.json"), "{output:?}");
}

// Progress reaches the event stream.

/// Puts a `claude` on the runner's `PATH` that prints `lines`, and a run's file for it.
fn prints(run: &Run, lines: &[Value]) {
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    run.input_file("lines.jsonl", &text)
        .claude(&format!("cat > /dev/null; cat '{}'", run.input().join("lines.jsonl").display()))
        .file(json!({"format": 1, "harness": {"kind": "claudeCode"}, "prompt": ""}));
}

fn progress_call(id: &str, message: &str) -> Value {
    json!({"type": "assistant", "parent_tool_use_id": "toolu_task", "message": {"id": "msg_1", "content": [
        {"type": "tool_use", "id": id, "name": "mcp__cicada__report_progress", "input": {"message": message}}]}})
}

fn tool_result(id: &str, is_error: bool, text: &str) -> Value {
    json!({"type": "user", "parent_tool_use_id": "toolu_task", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": id, "is_error": is_error, "content": [{"type": "text", "text": text}]}]}})
}

#[test]
fn a_progress_report() {
    let run = Run::new();
    prints(&run, &[progress_call("toolu_1", "tests pass"), tool_result("toolu_1", false, "ok")]);
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(kinds(&ended.stdout), ["started", "toolCall", "toolResult", "progress", "ended"]);
    let progress = &ended.stdout[3];
    assert_eq!((&progress["text"], &progress["stream"]), (&json!("tests pass"), &json!("out")));
    assert_eq!((&progress["item"], &progress["parent"]), (&json!("toolu_1"), &json!("toolu_task")));
    assert_eq!(ended.transcript, ended.stdout);
}

#[test]
fn a_refused_report() {
    let run = Run::new();
    let other = json!({"type": "assistant", "message": {"id": "msg_2", "content": [
        {"type": "tool_use", "id": "toolu_2", "name": "mcp__other__report_progress", "input": {"message": "x"}}]}});
    prints(
        &run,
        &[
            progress_call("toolu_1", ""),
            tool_result("toolu_1", true, "`message` must be a string of 1 to 2,000 characters; it has 0."),
            other,
            tool_result("toolu_2", false, "ok"),
        ],
    );
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(kinds(&ended.stdout), ["started", "toolCall", "toolResult", "toolCall", "toolResult", "ended"]);
}

// Events go to stdout and the transcript; a Claude Code session is kept.

#[test]
fn a_large_tool_result_is_cut_on_stdout_and_whole_in_the_transcript() {
    let run = Run::new();
    let result = json!({"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": "toolu_1", "content": "x".repeat(100 * 1024)}]}});
    let delta = json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0,
        "delta": {"type": "text_delta", "text": "Do"}}});
    run.input_file("lines.jsonl", &format!("{result}\n{delta}\n"))
        .claude(&format!("cat > /dev/null; cat '{}'", run.input().join("lines.jsonl").display()))
        .file(json!({"format": 1, "harness": {"kind": "claudeCode"}, "prompt": ""}));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(kinds(&ended.stdout), ["started", "toolResult", "delta", "ended"]);
    assert_eq!(kinds(&ended.transcript), ["started", "toolResult", "ended"]);
    let (line, whole) = (&ended.stdout[1], &ended.transcript[1]);
    assert_eq!(line["cut"], true);
    assert_eq!(line["seq"], whole["seq"]);
    assert!(whole.get("cut").is_none());
    assert_eq!(whole["output"], "x".repeat(100 * 1024));
    let start = line["output"].as_str().unwrap();
    assert!(start.starts_with("\"xxx") && start.len() > 10_000, "{} bytes", start.len());
    assert_eq!(ended.end["lastSeq"], ended.transcript[2]["seq"]);
    assert_eq!(ended.transcript[2]["seq"], 4);
}

#[test]
fn a_claude_code_session_is_kept() {
    let run = Run::new();
    run.claude(KEEPS_ITS_CONFIG)
        .input_file("skills/review/SKILL.md", "Review.")
        .file(json!({"format": 1, "harness": {"kind": "claudeCode"}, "prompt": ""}));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(
        fs::read_to_string(run.out().join("session/s-1.jsonl")).unwrap(),
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"Review it.\"}}\n"
    );
    assert_eq!(ended.end["session"], "s-1");
}

// The runner reports how the run ended.

const SCHEMA: &str = r#"{"type": "object", "required": ["summary"]}"#;

fn with_schema(script: &str) -> Value {
    json!({"format": 1, "harness": command(script), "prompt": "", "outputSchema": serde_json::from_str::<Value>(SCHEMA).unwrap()})
}

#[test]
fn a_valid_result_completes_and_end_json_is_the_runner_own() {
    let run = Run::new();
    let out = run.out();
    let script = format!(
        r#"echo '{{"summary": "done"}}' > '{0}/result.json'; echo '{{"outcome": "completed"}}' > '{0}/end.json'"#,
        out.display()
    );
    run.file(with_schema(&script));
    let ended = run.run();
    assert_eq!(ended.code, Some(0));
    assert_eq!(ended.end, json!({"outcome": "completed", "exitCode": 0, "lastSeq": 2}));
}

#[test]
fn an_invalid_result_names_the_field() {
    let run = Run::new();
    run.file(with_schema(&format!(r#"echo '{{"title": "x"}}' > '{}/result.json'"#, run.out().display())));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(4), "invalidOutput"));
    assert!(ended.message().contains("summary"), "{}", ended.message());
}

#[test]
fn a_missing_result_is_invalid_output_and_without_a_schema_the_result_is_not_read() {
    let run = Run::new();
    run.file(with_schema("true"));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(4), "invalidOutput"));
    assert!(ended.message().contains("missing"), "{}", ended.message());

    let run = Run::new();
    let script = format!("echo 'not json' > '{}/result.json'", run.out().display());
    run.file(json!({"format": 1, "harness": command(&script), "prompt": ""}));
    assert_eq!(run.run().outcome(), "completed");
}

#[test]
fn a_partial_result_left_behind_is_removed() {
    let run = Run::new();
    let partial = run.out().join(".result.json.partial");
    run.file(with_schema(&format!(r#"echo '{{"summary": "ha' > '{}'"#, partial.display())));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(4), "invalidOutput"));
    assert!(ended.message().contains("missing"), "{}", ended.message());
    assert!(!partial.exists());
}

#[test]
fn a_failing_program_fails_even_with_a_valid_result() {
    let run = Run::new();
    run.file(with_schema(&format!(r#"echo '{{"summary": "x"}}' > '{}/result.json'; exit 1"#, run.out().display())));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(3), "programFailed"));
    assert_eq!(ended.end["exitCode"], 1);
}

#[test]
fn a_program_that_cannot_start_fails() {
    let run = Run::new();
    run.file(json!({"format": 1, "harness": {"kind": "command", "argv": ["/nonexistent/agent"]}, "prompt": ""}));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(3), "programFailed"));
    assert!(ended.message().contains("/nonexistent/agent"), "{}", ended.message());
}

#[test]
fn claude_code_out_of_turns_fails_with_its_reason() {
    let run = Run::new();
    run.claude(r#"cat > /dev/null; echo '{"type":"result","subtype":"error_max_turns","usage":{}}'; exit 0"#)
        .file(json!({"format": 1, "harness": {"kind": "claudeCode", "maxTurns": 1}, "prompt": "",
            "outputSchema": {"type": "object"}}));
    fs::write(run.out().join("result.json"), "{}").unwrap();
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(3), "programFailed"));
    assert_eq!(ended.end["reason"], "error_max_turns");
    assert_eq!(ended.end["exitCode"], 0);
}

// Nothing runs after the program.

#[test]
fn a_detached_process_is_killed_before_the_check() {
    let run = Run::new();
    let out = run.out().display().to_string();
    let script = format!(
        r#"echo '{{"summary": "at exit"}}' > '{out}/result.json'; (sleep 2; echo '{{}}' > '{out}/result.json') & exit 0"#
    );
    run.file(with_schema(&script));
    let started = Instant::now();
    let ended = run.run();
    assert!(started.elapsed() < Duration::from_secs(2), "the runner waited for the detached process");
    assert_eq!(ended.outcome(), "completed");
    std::thread::sleep(Duration::from_millis(2500).saturating_sub(started.elapsed()));
    assert_eq!(fs::read_to_string(run.out().join("result.json")).unwrap(), "{\"summary\": \"at exit\"}\n");
}

// A stop ends the run cleanly.

#[test]
fn sigterm_stops_the_run() {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;

    let run = Run::new();
    let pid = run.out().join("pid");
    let script = format!("echo $$ > '{0}.tmp'; mv '{0}.tmp' '{0}'; sleep 30; touch survived", pid.display());
    run.file(with_schema(&script));
    let child = run.start();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !pid.exists() {
        assert!(Instant::now() < deadline, "the program did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let program: i32 = fs::read_to_string(&pid).unwrap().trim().parse().unwrap();
    let stopped = Instant::now();
    kill(Pid::from_raw(child.id() as i32), Signal::SIGTERM).unwrap();
    let ended = run.wait(child, Duration::from_secs(10));
    assert!(stopped.elapsed() < Duration::from_secs(10));
    assert_eq!((ended.code, ended.outcome()), (Some(5), "stopped"));
    assert_eq!(ended.end["lastSeq"], 1);
    while kill(Pid::from_raw(program), None).is_ok() {
        assert!(Instant::now() < deadline, "the program still runs");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!run.work().join("survived").exists());
}
