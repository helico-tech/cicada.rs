//! The program as its user runs it, on SQLite: `dev`, and the commands of the same binary against it. It uses only the
//! standard library, so that nothing here hides a missing part of `cicada`.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// The node and its folder, both gone at the end of the test, also when it fails.
struct Node {
    process: Child,
    folder: PathBuf,
    url: String,
    types: String,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// The program in `folder`, with no setting of the shell that runs the test, and no Docker.
fn program(folder: &PathBuf) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cicada-one-line"));
    command
        .current_dir(folder)
        .env_clear()
        .env("CICADA_CONFIG", folder.join("no-config.toml"))
        .env("DOCKER_HOST", "unix:///nonexistent/docker.sock");
    command
}

impl Node {
    fn start() -> Self {
        let folder = std::env::temp_dir().join(format!("cicada-one-line-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut command = program(&folder);
        let process = command.args(["dev", "--listen", "127.0.0.1:0"]).stdout(Stdio::piped()).spawn().unwrap();
        let mut node = Self { process, folder, url: String::new(), types: String::new() };
        let mut lines = BufReader::new(node.process.stdout.take().unwrap()).lines().map(Result::unwrap);
        // A node that fails closes its output, which ends the search.
        let mut after = |start: &str| lines.find_map(|line| line.strip_prefix(start).map(str::to_owned));
        node.url = after("Listening on ").expect("the node listens");
        node.types = after("Types: ").expect("the node names its types");
        std::thread::spawn(move || lines.for_each(drop)); // so that its log never fills the pipe
        node
    }

    /// What `args` against this node print.
    fn run(&self, args: &[&str]) -> String {
        let output = program(&self.folder).args(["--server", &self.url]).args(args).output().unwrap();
        let text = [output.stdout, output.stderr].map(|bytes| String::from_utf8(bytes).unwrap()).concat();
        assert!(output.status.success(), "{args:?}: {text}");
        text
    }
}

#[test]
fn one_line_hosts_an_actor_a_flow_and_the_container_job() {
    let node = Node::start();
    let hosted: Vec<_> = node.types.split(',').map(str::trim).collect();
    assert_eq!(hosted, ["counter", "builds", "cicada.container"]);
    assert!(node.folder.join(".cicada/dev.db").is_file(), "the store is SQLite");

    node.run(&["send", "counter/a", "--type", "Add", "--payload", r#"{"amount":5}"#, "--create", "--wait"]);
    let counter = node.run(&["get", "actor", "counter/a", "-o", "json"]);
    assert!(counter.contains(r#""total": 5"#), "{counter}");

    // `run` uses the routes of flow runs, which exist because `app` and `actors` are both on.
    let built = node.run(&["run", "builds/a", "--input", r#"{"name":"docs"}"#, "--wait"]);
    assert!(built.contains("docs needs no build"), "{built}");
}
