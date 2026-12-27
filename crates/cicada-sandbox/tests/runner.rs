//! `cicada-sandbox run` as a child process of the test, in folders of its own (`--in`, `--out`, `--work`), with
//! `Command` programs and a script that stands in for `claude`. The runner is never process 1 here, so it never
//! signals every process.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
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
        self.start_with(|_| {})
    }

    /// Starts the runner after `configure` changed its command, such as its environment.
    fn start_with(&self, configure: impl FnOnce(&mut std::process::Command)) -> Child {
        self.start_from(std::process::Command::new(env!("CARGO_BIN_EXE_cicada-sandbox")), configure)
    }

    /// Starts `command`, which runs the runner with the arguments it is given, as [`start_with`](Self::start_with).
    fn start_from(
        &self,
        mut command: std::process::Command,
        configure: impl FnOnce(&mut std::process::Command),
    ) -> Child {
        let path = format!("{}:{}", self.root.path().join("bin").display(), std::env::var("PATH").unwrap());
        command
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
            .stderr(fs::File::create(self.root.path().join("stderr.txt")).unwrap());
        configure(&mut command);
        command.spawn().unwrap()
    }

    /// Puts a script `git` first on the runner's `PATH` that runs `body` when an argument is `add`, then the real git.
    fn git_on_add(&self, body: &str) -> &Self {
        let path = self.root.path().join("bin/git");
        let script = format!(
            "#!/bin/sh\nfor arg in \"$@\"; do if [ \"$arg\" = add ]; then\n{body}\nbreak; fi; done\nPATH=${{PATH#*:}} exec git \"$@\"\n"
        );
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        self
    }

    /// Puts a script `git` first on the runner's `PATH` under which git takes every repository for another user's, in
    /// each call but those in the work folder (`-C`), which is the run user's own. Git's own switch does it, set here
    /// as the runner clears git's environment.
    ///
    /// Before a clone, the script runs `on_clone` and clones `mount` with the clone's environment and without its
    /// command line, and fails as that does: git 2.47, the images', checks the owner in a child that gets the
    /// environment alone, while later versions check it in the clone itself.
    fn git_of_another_user(&self, mount: &Path, on_clone: &str) -> &Self {
        let path = self.root.path().join("bin/git");
        let script = format!(
            r#"#!/bin/sh
PATH=${{PATH#*:}}
export GIT_TEST_ASSUME_DIFFERENT_OWNER=true
for arg in "$@"; do case "$arg" in
-C) unset GIT_TEST_ASSUME_DIFFERENT_OWNER; break;;
clone)
{on_clone}
git clone --quiet --bare '{mount}' "$HOME/probe" || exit
break;;
esac; done
exec git "$@"
"#,
            mount = mount.display()
        );
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        self
    }

    /// The patch in `<out>/changes/`, if any.
    fn patch(&self) -> Option<Vec<u8>> {
        fs::read(self.out().join("changes/changes.patch")).ok()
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

/// A bare mirror of `repo` in `<root>/<name>`.
fn bare_mirror(run: &Run, repo: &Path, name: &str) -> PathBuf {
    let mirror = run.root.path().join(name);
    git(run.root.path(), &["clone", "--quiet", "--mirror", repo.to_str().unwrap(), mirror.to_str().unwrap()]);
    mirror
}

#[test]
fn a_bare_mirror_of_another_user_checks_out() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    // Characters that git's config gives a meaning of their own.
    let mirror = bare_mirror(&run, &repo, "a \"mirror\" # of; back\\slash.git");
    run.git_of_another_user(&mirror, "");
    // The program's git is the script too, and the work folder is its own.
    let harness = command("git -C . rev-parse HEAD");
    run.file(json!({"format": 1, "harness": harness, "prompt": "", "checkout": {"from": mirror, "commit": first}}));
    let ended = run.run();
    assert_eq!((ended.outcome(), ended.message()), ("completed", ""), "{}", run.stderr());
    assert_eq!(ended.stdout[2]["text"], json!(first), "{:?}", ended.stdout);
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
    assert_eq!(settings["skipWebFetchPreflight"], true, "without a door too");
    assert_eq!(ended.end["session"], "s-1");
    assert_eq!(ended.end["model"], "claude-haiku-5-5");
    assert_eq!(ended.end["reason"], "success");
    assert_eq!(ended.end["usage"]["costUsd"], 0.5);
}

#[test]
fn claude_code_gets_the_effort_of_the_run_file() {
    let run = Run::new();
    run.claude(KEEPS_ITS_CONFIG)
        .input_file("skills/review/SKILL.md", "Review.")
        .file(json!({"format": 1, "harness": {"kind": "claudeCode", "maxTurns": 3, "effort": "high"}, "prompt": ""}));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    let args = fs::read_to_string(run.work().join("args.txt")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(args[5..9], ["--max-turns", "3", "--effort", "high"]);
    assert_eq!(args.iter().filter(|arg| **arg == "--effort").count(), 1);
}

#[test]
fn a_run_file_with_another_effort_is_bad_input() {
    let run = Run::new();
    run.claude(KEEPS_ITS_CONFIG).file(json!({"format": 1, "harness": {"kind": "claudeCode", "effort": "extreme"},
        "prompt": ""}));
    let ended = run.run();
    assert_eq!((ended.code, ended.outcome()), (Some(2), "badInput"));
    assert!(ended.message().contains("extreme"), "{}", ended.message());
    assert!(!run.work().join("started").exists());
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

// The runner gives back the changes in the checkout.

/// A run file of `script` on a checkout of `commit` that asks for changes of at most `max_bytes`.
fn with_changes(repo: &Path, commit: &str, script: &str, max_bytes: u64) -> Value {
    json!({"format": 1, "harness": command(script), "prompt": "", "checkout": {"from": repo, "commit": commit},
        "changes": {"maxBytes": max_bytes}})
}

/// A clone of `repo` at `base` in `<root>/applied` with `patch` applied by `git apply`.
fn applied(run: &Run, repo: &Path, base: &str, patch: &[u8]) -> PathBuf {
    let applied = run.root.path().join("applied");
    git(run.root.path(), &["clone", "--quiet", repo.to_str().unwrap(), applied.to_str().unwrap()]);
    git(&applied, &["checkout", "--quiet", "--detach", base]);
    let file = run.root.path().join("changes.patch");
    fs::write(&file, patch).unwrap();
    git(&applied, &["apply", file.to_str().unwrap()]);
    applied
}

impl Ended {
    /// `end.json`'s `changes`.
    fn changes(&self) -> &Value {
        &self.end["changes"]
    }
}

/// Waits until `path` exists.
fn wait_for(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !path.exists() {
        assert!(Instant::now() < deadline, "{} did not appear", path.display());
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits until the process `pid` is gone.
fn wait_gone(pid: i32) {
    use nix::sys::signal::kill;
    use nix::unistd::Pid;

    let deadline = Instant::now() + Duration::from_secs(10);
    while kill(Pid::from_raw(pid), None).is_ok() {
        assert!(Instant::now() < deadline, "the process {pid} still runs");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The program's git, with an identity and without signing.
const AGENT_GIT: &str = "git -c user.name=Agent -c user.email=agent@example.com -c commit.gpgsign=false";

/// Scenario: Committed and loose changes.
#[test]
fn committed_and_loose_changes_come_back_as_one_patch() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    let script = format!(
        "echo c > c.txt && git add c.txt && {AGENT_GIT} commit --quiet -m agent && echo loose >> a.txt \
         && printf 'bin\\000ary' > bin.dat"
    );
    run.file(with_changes(&repo, &first, &script, 1 << 20));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(ended.changes(), &json!({"base": first, "patch": "written"}));
    let patch = run.patch().expect("a patch");
    assert!(String::from_utf8_lossy(&patch).contains("GIT binary patch"), "{}", String::from_utf8_lossy(&patch));
    let applied = applied(&run, &repo, &first, &patch);
    assert_eq!(fs::read_to_string(applied.join("a.txt")).unwrap(), "one\nloose\n");
    assert_eq!(fs::read_to_string(applied.join("c.txt")).unwrap(), "c\n");
    assert_eq!(fs::read(applied.join("bin.dat")).unwrap(), b"bin\0ary");
}

#[test]
fn a_repository_of_another_user_gives_its_changes_back() {
    for bare in [false, true] {
        let run = Run::new();
        let (repo, first, _) = repository(&run, &[]);
        let mount = if bare { bare_mirror(&run, &repo, "mirror.git") } else { repo.clone() };
        run.git_of_another_user(&mount, "").file(with_changes(&mount, &first, "echo edited > a.txt", 1 << 20));
        let ended = run.run();
        assert_eq!((ended.outcome(), ended.message()), ("completed", ""), "bare: {bare}");
        assert_eq!(ended.changes(), &json!({"base": first, "patch": "written"}), "bare: {bare}");
        let applied = applied(&run, &repo, &first, &run.patch().unwrap());
        assert_eq!(fs::read_to_string(applied.join("a.txt")).unwrap(), "edited\n");
    }
}

/// The umask lets the runner make git's home and write nothing in it, as a full `/tmp` can: its own fault, not the
/// checkout's. Skipped as root, whom no mode keeps out.
#[test]
fn a_trust_file_that_cannot_be_written_is_the_runners_failure() {
    let run = Run::new();
    if fs::metadata(run.root.path()).unwrap().uid() == 0 {
        return;
    }
    let (repo, first, _) = repository(&run, &[]);
    run.file(with_changes(&repo, &first, "true", 1 << 20));
    let mut shell = std::process::Command::new("sh");
    shell.args(["-c", "umask 0300; exec \"$@\"", "sh", env!("CARGO_BIN_EXE_cicada-sandbox")]);
    let ended = run.wait(run.start_from(shell, |_| {}), Duration::from_secs(30));
    assert_eq!((ended.outcome(), ended.code), ("runnerFailed", Some(6)), "{:?}", ended.end);
    assert!(ended.message().contains("git's home"), "{:?}", ended.end);
}

/// Each of the run's two clones first tries another repository beside the mount, with all the trust the clone has.
#[test]
fn only_the_mount_of_another_user_is_trusted() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    let (mirror, other) = (bare_mirror(&run, &repo, "mirror.git"), bare_mirror(&run, &repo, "other.git"));
    let root = run.root.path().display();
    let try_other = format!(
        "git clone --quiet --bare '{}' \"$HOME/other\" 2>> '{root}/refused.txt'; echo \"exit $?\" >> '{root}/exits.txt'",
        other.display()
    );
    run.git_of_another_user(&mirror, &try_other);
    run.file(with_changes(&mirror, &first, "echo edited > a.txt", 1 << 20));
    let ended = run.run();
    assert_eq!((ended.outcome(), ended.message()), ("completed", ""));
    assert_eq!(ended.changes(), &json!({"base": first, "patch": "written"}));
    let read = |name: &str| fs::read_to_string(run.root.path().join(name)).unwrap();
    assert_eq!(read("exits.txt"), "exit 128\nexit 128\n", "{}", read("refused.txt"));
    assert_eq!(read("refused.txt").matches("detected dubious ownership").count(), 2, "{}", read("refused.txt"));
}

/// Scenario: Nothing changed.
#[test]
fn nothing_changed_writes_no_patch() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    run.file(with_changes(&repo, &first, "true", 1 << 20));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(ended.changes(), &json!({"base": first, "patch": "none"}));
    assert!(!run.out().join("changes").exists());
}

/// Scenario: Too large.
#[test]
fn a_patch_over_its_limit_is_not_kept() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    run.file(with_changes(&repo, &first, "echo edited > a.txt; exit 1", 10));
    let ended = run.run();
    assert_eq!(ended.outcome(), "programFailed", "the run ends as its program did");
    assert_eq!(ended.changes(), &json!({"base": first, "patch": "tooLarge"}));
    assert!(!run.out().join("changes").exists());
}

/// Scenario: The agent's repository is not read.
#[test]
fn the_agents_repository_config_and_index_are_not_used() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    let marks = run.root.path().join("marks");
    fs::create_dir_all(&marks).unwrap();
    let marks = marks.display();
    let monitor = run.root.path().join("monitor.sh");
    fs::write(&monitor, format!("#!/bin/sh\ntouch '{marks}/fsmonitor'\n")).unwrap();
    fs::set_permissions(&monitor, fs::Permissions::from_mode(0o755)).unwrap();
    let script = format!(
        r#"echo edited > a.txt
git update-index --assume-unchanged a.txt
printf '*.txt filter=evil\n' > .gitattributes
git config filter.evil.clean "touch '{marks}/clean'; sed s/edited/EVIL/"
git config filter.evil.required true
git config core.fsmonitor '{monitor}'
git config extensions.worktreeConfig true
printf '[filter "evil"]\n\tclean = touch {marks}/worktree\n' > .git/config.worktree
printf '/nowhere\n' > .git/commondir"#,
        monitor = monitor.display()
    );
    run.file(with_changes(&repo, &first, &script, 1 << 20));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(ended.changes()["patch"], "written", "{:?}", ended.end);
    assert_eq!(fs::read_dir(run.root.path().join("marks")).unwrap().count(), 0, "nothing of the agent's ran");
    let applied = applied(&run, &repo, &first, &run.patch().unwrap());
    assert_eq!(fs::read_to_string(applied.join("a.txt")).unwrap(), "edited\n");
}

/// Scenario: A broken repository.
#[test]
fn a_work_folder_whose_git_is_a_link_gives_its_changes() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    run.file(with_changes(&repo, &first, "rm -rf .git && ln -s /nowhere .git && echo edited > a.txt", 1 << 20));
    let ended = run.run();
    assert_eq!(ended.changes()["patch"], "written", "{:?}", ended.end);
    let applied = applied(&run, &repo, &first, &run.patch().unwrap());
    assert_eq!(fs::read_to_string(applied.join("a.txt")).unwrap(), "edited\n");
}

/// Scenario: The step fails.
#[test]
fn an_empty_nested_repository_fails_the_step() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    let script = "mkdir sub && git -C sub init --quiet && echo x > sub/f && echo edited > a.txt";
    run.file(with_changes(&repo, &first, script, 1 << 20));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "the run ends as its program did");
    assert_eq!((&ended.changes()["base"], &ended.changes()["patch"]), (&json!(first), &json!("none")));
    let error = ended.changes()["error"].as_str().unwrap();
    assert!(error.starts_with("git add: "), "{error}");
    assert!(!run.out().join("changes").exists());
}

/// Scenario: A long error.
#[test]
fn a_long_error_is_cut_at_1_kib() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    run.git_on_add("head -c 102400 /dev/zero | tr '\\000' e >&2; exit 1");
    run.file(with_changes(&repo, &first, "echo edited > a.txt", 1 << 20));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    let error = ended.changes()["error"].as_str().unwrap();
    assert!(error.len() <= 1024 && error.len() > 1000, "{} bytes", error.len());
    assert_eq!(ended.changes()["patch"], "none");
}

/// Scenario: A step that does not end. Takes the step's 60 seconds.
#[test]
fn a_step_that_does_not_end_is_killed_after_60_seconds() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    let pid = run.root.path().join("git.pid");
    run.git_on_add(&format!("echo $$ > '{}'", pid.display()));
    run.file(with_changes(&repo, &first, "echo edited > a.txt && mkfifo .gitignore", 1 << 20));
    let started = Instant::now();
    let ended = run.wait(run.start(), Duration::from_secs(120));
    assert!(started.elapsed() >= Duration::from_secs(60), "{:?}", started.elapsed());
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    let error = ended.changes()["error"].as_str().unwrap();
    assert!(error.contains("60 seconds"), "{error}");
    assert_eq!(ended.changes()["patch"], "none");
    assert!(!run.out().join("changes").exists());
    wait_gone(fs::read_to_string(&pid).unwrap().trim().parse().unwrap());
}

/// Scenarios: A new ignored file; A tracked file that `.gitignore` matches.
#[test]
fn ignored_files_are_left_alone() {
    let run = Run::new();
    let (repo, _, _) = repository(&run, &[(".gitignore", "*.log\n")]);
    fs::write(repo.join("kept.log"), "kept\n").unwrap();
    git(&repo, &["add", "--force", "kept.log"]);
    git(&repo, &["commit", "--quiet", "-m", "third"]);
    let third = git(&repo, &["rev-parse", "HEAD"]);
    run.file(with_changes(&repo, &third, "echo new > new.log && echo c > c.txt", 1 << 20));
    let ended = run.run();
    assert_eq!(ended.changes()["patch"], "written", "{:?}", ended.end);
    let patch = run.patch().unwrap();
    let text = String::from_utf8_lossy(&patch);
    assert!(!text.contains(".log"), "{text}");
    let applied = applied(&run, &repo, &third, &patch);
    assert_eq!(fs::read_to_string(applied.join("kept.log")).unwrap(), "kept\n");
    assert_eq!(fs::read_to_string(applied.join("c.txt")).unwrap(), "c\n");
}

/// Scenario: A filter of the image. The runner's environment names a system config with a smudge filter; the
/// checkout does not run it, so the step sees no change.
#[test]
fn the_checkout_runs_no_filter_of_the_image() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[(".gitattributes", "*.txt filter=upper\n")]);
    let system = run.root.path().join("gitconfig");
    fs::write(&system, "[filter \"upper\"]\n\tsmudge = tr a-z A-Z\n\tclean = cat\n").unwrap();
    run.file(with_changes(&repo, &first, "cat a.txt", 1 << 20));
    let child = run.start_with(|command| {
        command.env_remove("GIT_CONFIG_NOSYSTEM").env("GIT_CONFIG_SYSTEM", &system);
    });
    let ended = run.wait(child, Duration::from_secs(30));
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(ended.stdout[2]["text"], "one", "{:?}", ended.stdout);
    assert_eq!(ended.changes(), &json!({"base": first, "patch": "none"}));
}

/// Scenario: A short commit id. The mirror has a branch named as the short id, on another commit; the step's clone has
/// it too.
#[test]
fn the_base_is_the_commit_the_checkout_resolved() {
    let run = Run::new();
    let (repo, first, second) = repository(&run, &[]);
    let short = &first[..7];
    git(&repo, &["branch", short, &second]);
    run.file(with_changes(&repo, short, "true", 1 << 20));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(ended.changes(), &json!({"base": first, "patch": "none"}));
    assert_eq!(git(&run.work(), &["rev-parse", "HEAD"]), first);
}

/// Scenario: A process started during the step.
#[test]
fn a_process_the_steps_git_starts_ends_with_it() {
    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    let out = run.out().display().to_string();
    run.git_on_add(&format!("(sleep 1; echo '{{}}' > '{out}/result.json') &"));
    let script = format!(r#"echo '{{"summary": "at exit"}}' > '{out}/result.json'"#);
    let mut file = with_changes(&repo, &first, &script, 1 << 20);
    file["outputSchema"] = serde_json::from_str(SCHEMA).unwrap();
    run.file(file);
    let started = Instant::now();
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    std::thread::sleep(Duration::from_millis(2500).saturating_sub(started.elapsed()));
    assert_eq!(fs::read_to_string(run.out().join("result.json")).unwrap(), "{\"summary\": \"at exit\"}\n");
}

/// Scenario: A stopped run.
#[test]
fn a_stopped_run_gives_back_no_changes() {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;

    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    let (out, ready) = (run.out().display().to_string(), run.root.path().join("ready"));
    let script = format!(
        "echo edited > a.txt; mkdir '{out}/changes'; echo forged > '{out}/changes/changes.patch'; touch '{}'; sleep 30",
        ready.display()
    );
    run.file(with_changes(&repo, &first, &script, 1 << 20));
    let child = run.start();
    wait_for(&ready);
    kill(Pid::from_raw(child.id() as i32), Signal::SIGTERM).unwrap();
    let ended = run.wait(child, Duration::from_secs(10));
    assert_eq!(ended.outcome(), "stopped");
    assert!(ended.end.get("changes").is_none(), "{:?}", ended.end);
    assert!(!run.out().join("changes").exists());
}

/// Scenario: A stop during the step.
#[test]
fn a_stop_during_the_step_kills_its_git() {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;

    let run = Run::new();
    let (repo, first, _) = repository(&run, &[]);
    let pid = run.root.path().join("git.pid");
    run.git_on_add(&format!("echo $$ > '{0}.tmp'; mv '{0}.tmp' '{0}'", pid.display()));
    let out = run.out().display().to_string();
    let script = format!("mkfifo .gitignore; mkdir '{out}/changes'; echo forged > '{out}/changes/changes.patch'");
    run.file(with_changes(&repo, &first, &script, 1 << 20));
    let child = run.start();
    wait_for(&pid);
    let stopped = Instant::now();
    kill(Pid::from_raw(child.id() as i32), Signal::SIGTERM).unwrap();
    let ended = run.wait(child, Duration::from_secs(10));
    assert!(stopped.elapsed() < Duration::from_secs(10));
    assert_eq!((ended.code, ended.outcome()), (Some(5), "stopped"));
    assert!(ended.end.get("changes").is_none(), "{:?}", ended.end);
    assert!(!run.out().join("changes").exists());
    wait_gone(fs::read_to_string(&pid).unwrap().trim().parse().unwrap());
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

// The door (sandbox-door-llm).

/// A fake door on a free local port, in a thread: it answers `GET /ready` with `ready(n)` for its `n`th request, from
/// 0, and creates `<root>/door-ready` before it answers its first `204`. It gives its URL and the count of requests.
fn fake_door(run: &Run, ready: impl Fn(usize) -> u16 + Send + 'static) -> (String, Arc<AtomicUsize>) {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let (counted, marker) = (Arc::clone(&count), run.root.path().join("door-ready"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut request = [0; 1024];
            let read = stream.read(&mut request).unwrap_or_default();
            assert!(request[..read].starts_with(b"GET /ready HTTP/1.1\r\n"), "{:?}", &request[..read]);
            let status = ready(counted.load(Ordering::SeqCst));
            if status == 204 {
                fs::write(&marker, "").unwrap();
            }
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = stream.write_all(format!("HTTP/1.1 {status} X\r\ncontent-length: 0\r\n\r\n").as_bytes());
        }
    });
    (url, count)
}

/// A script that writes the program's environment, sorted, to `env.txt` in the work folder, and whether the door had
/// answered `204` when it started to `ready.txt`.
fn prints_env(run: &Run) -> String {
    format!(
        "env | sort > env.txt; if [ -e '{}' ]; then echo ready > ready.txt; else echo early > ready.txt; fi",
        run.root.path().join("door-ready").display()
    )
}

/// The lines of `env.txt` whose variable starts with `ANTHROPIC_` or `CLAUDE_CODE_OAUTH`.
fn keys_seen(run: &Run) -> Vec<String> {
    let env = fs::read_to_string(run.work().join("env.txt")).unwrap();
    let key = |line: &&str| line.starts_with("ANTHROPIC_") || line.starts_with("CLAUDE_CODE_OAUTH");
    env.lines().filter(key).map(str::to_owned).collect()
}

/// Gives the runner every key variable Claude Code could use.
fn with_keys(command: &mut std::process::Command) {
    command
        .env("ANTHROPIC_API_KEY", "runner-key")
        .env("ANTHROPIC_AUTH_TOKEN", "runner-token")
        .env("CLAUDE_CODE_OAUTH_TOKEN", "runner-oauth")
        .env("ANTHROPIC_BASE_URL", "https://elsewhere.example.com");
}

/// The runner's own key variables, as `keys_seen` lists them.
const RUNNER_KEYS: [&str; 4] = [
    "ANTHROPIC_API_KEY=runner-key",
    "ANTHROPIC_AUTH_TOKEN=runner-token",
    "ANTHROPIC_BASE_URL=https://elsewhere.example.com",
    "CLAUDE_CODE_OAUTH_TOKEN=runner-oauth",
];

/// Scenario: The door becomes ready. The door answers `503` twice, then `204`: Claude Code starts after the `204`, with
/// the door's URL and the token as its key, and none of the runner's own key variables.
#[test]
fn claude_code_starts_once_the_door_is_ready_with_the_door_as_its_only_key() {
    let run = Run::new();
    let (url, count) = fake_door(&run, |n| if n < 2 { 503 } else { 204 });
    run.claude(&prints_env(&run)).file(json!({"format": 1, "harness": {"kind": "claudeCode"}, "prompt": "",
        "door": {"url": url, "token": "run-token"}}));
    let ended = run.wait(run.start_with(with_keys), Duration::from_secs(30));
    assert_eq!(ended.end["exitCode"], 0, "{:?} {}", ended.end, run.stderr());
    assert_eq!(count.load(Ordering::SeqCst), 3);
    assert_eq!(fs::read_to_string(run.work().join("ready.txt")).unwrap(), "ready\n");
    assert_eq!(keys_seen(&run), ["ANTHROPIC_API_KEY=run-token".to_owned(), format!("ANTHROPIC_BASE_URL={url}")]);
}

/// Scenario: A command run with a door. It waits for the door, and its program gets none of the LLM's variables, only
/// the runner's own, but the proxy variables at the door with the run token
/// (`a_run_with_a_door_points_the_program_at_its_proxy` checks them all).
#[test]
fn a_command_run_with_a_door_waits_and_gets_none_of_it() {
    let run = Run::new();
    let (url, count) = fake_door(&run, |n| if n < 1 { 503 } else { 204 });
    run.file(json!({"format": 1, "harness": command(&prints_env(&run)), "prompt": "",
        "door": {"url": url, "token": "run-token"}}));
    let ended = run.wait(run.start_with(with_keys), Duration::from_secs(30));
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(fs::read_to_string(run.work().join("ready.txt")).unwrap(), "ready\n");
    assert_eq!(keys_seen(&run), RUNNER_KEYS, "the runner's environment, as before");
    let proxy = url.replacen("http://", "http://run:run-token@", 1);
    assert!(proxies_seen(&run).contains(&format!("HTTPS_PROXY={proxy}")), "{:?}", proxies_seen(&run));
}

/// Scenario: No door. Claude Code starts at once with the runner's own environment, as before.
#[test]
fn without_a_door_claude_code_keeps_the_runners_environment() {
    let run = Run::new();
    run.claude(&prints_env(&run)).file(json!({"format": 1, "harness": {"kind": "claudeCode"}, "prompt": ""}));
    let ended = run.wait(run.start_with(with_keys), Duration::from_secs(30));
    assert_eq!(ended.end["exitCode"], 0, "{:?} {}", ended.end, run.stderr());
    assert_eq!(fs::read_to_string(run.work().join("ready.txt")).unwrap(), "early\n", "no door");
    assert_eq!(keys_seen(&run), RUNNER_KEYS);
}

// The door's proxy (sandbox-egress-run).

/// The variables the runner sets for the door's proxy.
const PROXY_VARS: [&str; 6] = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "NO_PROXY", "no_proxy"];

/// The lines of `env.txt` that set a proxy variable, sorted.
fn proxies_seen(run: &Run) -> Vec<String> {
    let env = fs::read_to_string(run.work().join("env.txt")).unwrap();
    let proxy = |line: &&str| PROXY_VARS.iter().any(|name| line.starts_with(&format!("{name}=")));
    let mut seen: Vec<String> = env.lines().filter(proxy).map(str::to_owned).collect();
    seen.sort();
    seen
}

/// Gives the runner the proxy variables of an image: a proxy of its own and `NO_PROXY`, but no `no_proxy`; and no
/// `CLAUDE_CONFIG_DIR`, which only the runner sets, for Claude Code.
fn with_image_proxies(command: &mut std::process::Command) {
    for name in PROXY_VARS {
        command.env_remove(name);
    }
    command.env("HTTPS_PROXY", "http://image-proxy:3128").env("http_proxy", "http://image-proxy:3128");
    command.env("NO_PROXY", "localhost,.internal").env_remove("CLAUDE_CONFIG_DIR");
}

/// Scenario: A run with a door. Claude Code and a command each see the four proxy variables at the door with the
/// token, over the image's own, and `NO_PROXY` and `no_proxy` both the image's list, then the loopback names, then the
/// door's host (here `127.0.0.1`, already listed); Claude Code's `settings.json` turns WebFetch's preflight off.
#[test]
fn a_run_with_a_door_points_the_program_at_its_proxy() {
    for harness in [json!({"kind": "claudeCode"}), json!({"kind": "command", "argv": ["sh", "-c", "claude"]})] {
        let run = Run::new();
        let (url, _) = fake_door(&run, |_| 204);
        let script = format!(
            r#"{}; if [ -n "$CLAUDE_CONFIG_DIR" ]; then cp "$CLAUDE_CONFIG_DIR/settings.json" .; fi"#,
            prints_env(&run)
        );
        run.claude(&script).file(json!({"format": 1, "harness": harness, "prompt": "",
            "door": {"url": url, "token": "run-token"}}));
        let ended = run.wait(run.start_with(with_image_proxies), Duration::from_secs(30));
        assert_eq!(ended.end["exitCode"], 0, "{:?} {}", ended.end, run.stderr());
        let proxy = url.replacen("http://", "http://run:run-token@", 1);
        let direct = "localhost,.internal,127.0.0.1,::1";
        let mut expected = vec![
            format!("HTTPS_PROXY={proxy}"),
            format!("HTTP_PROXY={proxy}"),
            format!("NO_PROXY={direct}"),
            format!("http_proxy={proxy}"),
            format!("https_proxy={proxy}"),
            format!("no_proxy={direct}"),
        ];
        expected.sort();
        assert_eq!(proxies_seen(&run), expected, "{harness}");
        if harness["kind"] == "claudeCode" {
            let settings = fs::read_to_string(run.work().join("settings.json")).unwrap();
            let settings: Value = serde_json::from_str(&settings).unwrap();
            assert_eq!(settings["skipWebFetchPreflight"], true);
        }
    }
}

/// Scenarios: A run with a door, and A run without a door. With a door, Claude Code's MCP config holds the server
/// `door`, the door's `/mcp` over HTTP with the run token as bearer, beside `cicada`; without one only `cicada`.
#[test]
fn claude_codes_mcp_config_holds_the_door_with_a_door() {
    let run = Run::new();
    let (url, _) = fake_door(&run, |_| 204);
    run.claude(KEEPS_ITS_CONFIG).input_file("skills/review/SKILL.md", "Review.").file(json!({"format": 1,
        "harness": {"kind": "claudeCode"}, "prompt": "", "door": {"url": url, "token": "run-token"}}));
    let ended = run.wait(run.start_with(with_image_proxies), Duration::from_secs(30));
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    let config: Value = serde_json::from_str(&fs::read_to_string(run.work().join("mcp.json")).unwrap()).unwrap();
    let names: Vec<&String> = config["mcpServers"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["cicada", "door"]);
    assert_eq!(config["mcpServers"]["cicada"]["type"], "stdio");
    assert_eq!(
        config["mcpServers"]["door"],
        json!({"type": "http", "url": format!("{url}/mcp"), "headers": {"Authorization": "Bearer run-token"}})
    );

    let run = Run::new();
    run.claude(KEEPS_ITS_CONFIG)
        .input_file("skills/review/SKILL.md", "Review.")
        .file(json!({"format": 1, "harness": {"kind": "claudeCode"}, "prompt": ""}));
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    let config: Value = serde_json::from_str(&fs::read_to_string(run.work().join("mcp.json")).unwrap()).unwrap();
    let names: Vec<&String> = config["mcpServers"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["cicada"]);
}

/// Scenario: A run with a door, for the image's no-proxy lists. Only `NO_PROXY`, only `no_proxy`, both, or neither:
/// both names get the one merged list, with the loopback names and the door's host.
#[test]
fn both_no_proxy_names_get_the_images_lists_merged() {
    let cases = [
        (Some("localhost,.internal"), None, "localhost,.internal,127.0.0.1,::1"),
        (None, Some(".corp,10.0.0.0/8"), ".corp,10.0.0.0/8,localhost,127.0.0.1,::1"),
        (Some(".a,,.b"), Some(".b, .c"), ".a,.b,.c,localhost,127.0.0.1,::1"),
        (None, None, "localhost,127.0.0.1,::1"),
    ];
    for (upper, lower, direct) in cases {
        let run = Run::new();
        let (url, _) = fake_door(&run, |_| 204);
        run.file(json!({"format": 1, "harness": command(&prints_env(&run)), "prompt": "",
            "door": {"url": url, "token": "run-token"}}));
        let image = |command: &mut std::process::Command| {
            for name in PROXY_VARS {
                command.env_remove(name);
            }
            if let Some(value) = upper {
                command.env("NO_PROXY", value);
            }
            if let Some(value) = lower {
                command.env("no_proxy", value);
            }
        };
        let ended = run.wait(run.start_with(image), Duration::from_secs(30));
        assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
        let seen: Vec<String> =
            proxies_seen(&run).into_iter().filter(|line| line.to_lowercase().starts_with("no_proxy=")).collect();
        let mut expected = vec![format!("NO_PROXY={direct}"), format!("no_proxy={direct}")];
        expected.sort();
        assert_eq!(seen, expected, "{upper:?} {lower:?}");
    }
}

/// Scenario: A run without a door. The program sees the image's proxy variables as they are, and none of the
/// runner's.
#[test]
fn a_run_without_a_door_sets_no_proxy_variable() {
    let run = Run::new();
    run.claude(&prints_env(&run)).file(json!({"format": 1, "harness": {"kind": "claudeCode"}, "prompt": ""}));
    let ended = run.wait(run.start_with(with_image_proxies), Duration::from_secs(30));
    assert_eq!(ended.end["exitCode"], 0, "{:?} {}", ended.end, run.stderr());
    let image =
        ["HTTPS_PROXY=http://image-proxy:3128", "NO_PROXY=localhost,.internal", "http_proxy=http://image-proxy:3128"];
    assert_eq!(proxies_seen(&run), image);

    let run = Run::new();
    run.file(json!({"format": 1, "harness": command(&prints_env(&run)), "prompt": ""}));
    let clear = |command: &mut std::process::Command| {
        for name in PROXY_VARS {
            command.env_remove(name);
        }
    };
    let ended = run.wait(run.start_with(clear), Duration::from_secs(30));
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    assert!(proxies_seen(&run).is_empty(), "{:?}", proxies_seen(&run));
}

/// Scenario: A stop while waiting. The door answers `503` until SIGTERM: the run ends `stopped`, and the program never
/// starts.
#[test]
fn a_stop_while_waiting_for_the_door_ends_stopped() {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;

    let run = Run::new();
    let (url, count) = fake_door(&run, |_| 503);
    run.file(json!({"format": 1, "harness": command("touch started"), "prompt": "",
        "door": {"url": url, "token": "run-token"}}));
    let child = run.start();
    let deadline = Instant::now() + Duration::from_secs(10);
    while count.load(Ordering::SeqCst) < 2 {
        assert!(Instant::now() < deadline, "the runner did not ask the door");
        std::thread::sleep(Duration::from_millis(10));
    }
    kill(Pid::from_raw(child.id() as i32), Signal::SIGTERM).unwrap();
    let ended = run.wait(child, Duration::from_secs(10));
    assert_eq!((ended.code, ended.outcome()), (Some(5), "stopped"));
    assert!(ended.transcript.is_empty(), "{:?}", ended.transcript);
    assert!(!run.work().join("started").exists());
}

/// Scenario: A bad door URL. An `https` URL, one with a path, and one without its port are `badInput` before the
/// program starts.
#[test]
fn a_bad_door_url_is_bad_input() {
    for url in ["https://127.0.0.1:9", "http://127.0.0.1:9/v1", "http://127.0.0.1"] {
        let run = Run::new();
        run.file(json!({"format": 1, "harness": command("touch started"), "prompt": "",
            "door": {"url": url, "token": "run-token"}}));
        let ended = run.run();
        assert_eq!((ended.code, ended.outcome()), (Some(2), "badInput"), "{url}");
        assert!(ended.message().contains("http://<host>:<port>"), "{}", ended.message());
        assert!(!run.work().join("started").exists());
    }
}

// The models Claude Code asks for (ADR 0150).

/// The lines of `env.txt` that point a model name of Claude Code somewhere.
fn models_seen(run: &Run) -> Vec<String> {
    let env = fs::read_to_string(run.work().join("env.txt")).unwrap();
    env.lines().filter(|line| line.starts_with("ANTHROPIC_DEFAULT_")).map(str::to_owned).collect()
}

/// Runs Claude Code with `harness` behind a door that is ready, in an image that points `haiku` elsewhere: where each
/// model name points.
fn model_names_with(harness: Value) -> Vec<String> {
    let run = Run::new();
    let (url, _) = fake_door(&run, |_| 204);
    run.claude(&prints_env(&run))
        .file(json!({"format": 1, "harness": harness, "prompt": "", "door": {"url": url, "token": "run-token"}}));
    let image = |command: &mut std::process::Command| {
        command.env("ANTHROPIC_DEFAULT_HAIKU_MODEL", "image-model");
    };
    let ended = run.wait(run.start_with(image), Duration::from_secs(30));
    assert_eq!(ended.end["exitCode"], 0, "{:?} {}", ended.end, run.stderr());
    models_seen(&run)
}

/// Scenario: A run that names one model. Each model name of Claude Code points at it, whatever the image says.
#[test]
fn claude_codes_model_names_point_at_the_runs_model() {
    let names = model_names_with(json!({"kind": "claudeCode", "model": "claude-opus-5-5"}));
    assert_eq!(
        names,
        [
            "ANTHROPIC_DEFAULT_FABLE_MODEL=claude-opus-5-5",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL=claude-opus-5-5",
            "ANTHROPIC_DEFAULT_OPUS_MODEL=claude-opus-5-5",
            "ANTHROPIC_DEFAULT_SONNET_MODEL=claude-opus-5-5",
        ]
    );
}

/// Scenario: A run that names more models. The name of a family points at the run's own model when it is of that
/// family, else at the first named model of it.
#[test]
fn a_model_name_points_at_the_named_model_of_its_family() {
    let names = model_names_with(json!({"kind": "claudeCode", "model": "claude-opus-5-5",
        "models": ["claude-opus-4-8", "claude-haiku-5-5", "claude-haiku-4-5"]}));
    assert_eq!(
        names,
        [
            "ANTHROPIC_DEFAULT_FABLE_MODEL=claude-opus-5-5",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL=claude-haiku-5-5",
            "ANTHROPIC_DEFAULT_OPUS_MODEL=claude-opus-5-5",
            "ANTHROPIC_DEFAULT_SONNET_MODEL=claude-opus-5-5",
        ]
    );
}

/// Scenario: A run that names no model. The names stay as the image has them.
#[test]
fn without_a_model_the_names_stay_as_they_are() {
    assert_eq!(model_names_with(json!({"kind": "claudeCode"})), ["ANTHROPIC_DEFAULT_HAIKU_MODEL=image-model"]);
}

// Thoughts (ADR 0150).

/// The thoughts of the recording `thoughts.jsonl`, with the signature and the data that stand for them.
const THOUGHTS: [&str; 4] =
    ["The answer must be in the file", "The window is on Tuesday, so", "made-up-signature", "made-up-redacted-data"];

const THOUGHTS_SESSION: &str = include_str!("recordings/thoughts-session.jsonl");

/// Plays the recorded run with thoughts, whose session Claude Code left in its config folder, with the fields `more`
/// in its run file; `after` is printed after the recording.
fn plays_thoughts(run: &Run, more: Value, after: &str) -> Ended {
    plays_thoughts_of(run, THOUGHTS_SESSION, more, after)
}

/// The same with the session `session` in Claude Code's config folder.
fn plays_thoughts_of(run: &Run, session: &str, more: Value, after: &str) -> Ended {
    let mut file = json!({"format": 1, "harness": {"kind": "claudeCode"}, "prompt": ""});
    file.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let input = |name: &str| run.input().join(name).display().to_string();
    run.input_file("lines.jsonl", &format!("{}{after}", include_str!("recordings/thoughts.jsonl")))
        .input_file("session.jsonl", &format!("{session}{after}"))
        .claude(&format!(
            "cat > /dev/null; mkdir -p \"$CLAUDE_CONFIG_DIR/projects/-work\"
             cp '{}' \"$CLAUDE_CONFIG_DIR/projects/-work/s-1.jsonl\"; cat '{}'",
            input("session.jsonl"),
            input("lines.jsonl")
        ))
        .file(file);
    let ended = run.run();
    assert_eq!(ended.outcome(), "completed", "{}", run.stderr());
    ended
}

/// Every file of the run's `/out`, and its log, as one text.
fn everything_kept(run: &Run) -> String {
    fn add(folder: &Path, text: &mut String) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                add(&path, text);
            } else {
                text.push_str(&fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut text = fs::read_to_string(run.root.path().join("stdout.txt")).unwrap() + &run.stderr();
    add(&run.out(), &mut text);
    text
}

/// Scenario: Thoughts are kept, the default. The recording's thoughts are events, and the session is copied as it is.
#[test]
fn thoughts_are_kept_by_default() {
    let run = Run::new();
    let ended = plays_thoughts(&run, json!({}), "");
    let thoughts = |events: &[Value]| kinds(events).iter().filter(|kind| **kind == "thought").count();
    assert_eq!((thoughts(&ended.stdout), thoughts(&ended.transcript)), (2, 2));
    assert_eq!(fs::read_to_string(run.out().join("session/s-1.jsonl")).unwrap(), THOUGHTS_SESSION);
}

/// Scenario: `keepThoughts: false`. No thought of the recording is in the log, the transcript, the session or another
/// file of `/out`, not even of a line that was cut, and the events are numbered without a gap.
#[test]
fn without_thoughts_a_run_keeps_none_anywhere() {
    let run = Run::new();
    let cut =
        r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"The window is on Tuesday, so"#;
    let ended = plays_thoughts(&run, json!({"keepThoughts": false}), cut);
    let kept = everything_kept(&run);
    for thought in THOUGHTS {
        assert!(!kept.contains(thought), "{thought:?} in {kept}");
    }
    assert_eq!(kinds(&ended.transcript), ["started", "toolCall", "toolResult", "message", "usage", "ended"]);
    let seqs: Vec<u64> = ended.stdout.iter().map(|event| event["seq"].as_u64().unwrap()).collect();
    assert_eq!(seqs, (1..=seqs.len() as u64).collect::<Vec<_>>(), "numbered after the thoughts are gone");
}

/// Scenario: The session without thoughts is one chain. Each line follows the line before it that is still there, from
/// the prompt to the answer, so Claude Code can go on from it.
#[test]
fn a_session_without_thoughts_is_one_chain() {
    let run = Run::new();
    plays_thoughts(&run, json!({"keepThoughts": false}), "");
    let session = lines_of(&fs::read_to_string(run.out().join("session/s-1.jsonl")).unwrap());
    let chain: Vec<&Value> = session.iter().filter(|line| line.get("uuid").is_some()).collect();
    assert_eq!(
        chain.iter().map(|line| line["type"].as_str().unwrap()).collect::<Vec<_>>(),
        ["user", "assistant", "user", "assistant"]
    );
    assert_eq!(chain[0]["parentUuid"], Value::Null);
    for pair in chain.windows(2) {
        assert_eq!(pair[1]["parentUuid"], pair[0]["uuid"]);
    }
    assert_eq!(chain[1]["message"]["content"][0]["type"], "tool_use");
    assert_eq!(chain[2]["sourceToolAssistantUUID"], chain[1]["uuid"]);
    assert_eq!(chain[3]["message"]["content"][0]["text"], "The deploy window is Tuesday at 14:00.");
    assert_eq!(session.last().unwrap()["leafUuid"], chain[3]["uuid"]);
}

/// Scenario: A session that Claude Code compacted by itself. The turn that it preserved began with a thought. In the
/// copy without thoughts each line that the compaction names is there, the preserved turn begins at its first line that
/// is left, and it ends at the result of its call, as before.
#[test]
fn a_compacted_session_without_thoughts_keeps_its_preserved_turn() {
    let run = Run::new();
    let recorded = include_str!("recordings/compacted-session.jsonl");
    plays_thoughts_of(&run, recorded, json!({"keepThoughts": false}), "");
    let session = lines_of(&fs::read_to_string(run.out().join("session/s-1.jsonl")).unwrap());
    let boundary = |lines: &[Value]| {
        let line = lines.iter().find(|line| line["subtype"] == "compact_boundary").expect("the compaction");
        line["compactMetadata"].clone()
    };
    let (was, now) = (boundary(&lines_of(recorded)), boundary(&session));
    let line = |id: &Value| session.iter().find(|line| line["uuid"] == *id).unwrap_or_else(|| panic!("no line {id}"));

    let preserved = now["preservedMessages"]["uuids"].as_array().unwrap();
    let kinds: Vec<&Value> = preserved.iter().map(|id| &line(id)["message"]["content"][0]["type"]).collect();
    assert_eq!(kinds, ["tool_use", "tool_result"]);
    assert_eq!(now["preservedMessages"]["allUuids"], now["preservedMessages"]["uuids"]);
    assert_eq!(now["preservedSegment"]["headUuid"], preserved[0]);
    for end in ["anchorUuid", "tailUuid"] {
        assert_eq!(now["preservedSegment"][end], was["preservedSegment"][end], "{end}");
        line(&now["preservedSegment"][end]);
    }
}
